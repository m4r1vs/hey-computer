// Warm idle-reaping Supertonic 3 TTS server & client over a Unix domain socket.
//
// Links directly against sherpa-onnx's C API (libsherpa-onnx-c-api) so TTS stays
// pure native C++/ONNX with zero Python overhead, zero cold-start latency between
// sentences once warm, instant barge-in abort on client disconnect, and automatic
// idle model unloading back to ~0 MB model RAM.

#include <cctype>
#include <cerrno>
#include <chrono>
#include <csignal>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <string>
#include <vector>

#include <fcntl.h>
#include <malloc.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/un.h>
#include <unistd.h>

#include <sherpa-onnx/c-api/c-api.h>

namespace {

volatile sig_atomic_t g_stop = 0;

void handle_signal(int) {
  g_stop = 1;
}

struct Options {
  std::string mode;  // "serve" or "synth"
  std::string socket_path;
  std::string model_dir;
  std::string lang = "en";
  int32_t sid = 5;       // M1
  float speed = 1.12f;   // HAL 2 cadence
  int32_t steps = 8;     // Smooth flow-matching steps
  int32_t threads = 4;
  int64_t idle_timeout_secs = 300;
};

std::string default_socket_path() {
  const char *runtime = std::getenv("XDG_RUNTIME_DIR");
  if (runtime && runtime[0] != '\0') {
    return std::string(runtime) + "/hey-computer-tts.sock";
  }
  return "/tmp/hey-computer-tts-" + std::to_string(getuid()) + ".sock";
}

std::string sanitize_lang(const std::string &raw) {
  std::string out;
  for (unsigned char c : raw) {
    if (std::isalpha(c)) {
      out.push_back(static_cast<char>(std::tolower(c)));
      if (out.size() >= 4) break;
    }
  }
  return out.empty() ? "en" : out;
}

std::string trim_and_collapse(const std::string &in) {
  std::string out;
  out.reserve(in.size());
  bool prev_space = true;
  for (unsigned char c : in) {
    if (c == '\r' || c == '\n' || c == '\t' || c == ' ') {
      if (!prev_space) {
        out.push_back(' ');
        prev_space = true;
      }
    } else {
      out.push_back(static_cast<char>(c));
      prev_space = false;
    }
  }
  while (!out.empty() && out.back() == ' ') {
    out.pop_back();
  }
  return out;
}

bool write_all_fd(int fd, const uint8_t *data, size_t len, bool is_socket) {
  size_t off = 0;
  while (off < len) {
    ssize_t n = is_socket
                    ? send(fd, data + off, len - off, MSG_NOSIGNAL)
                    : write(fd, data + off, len - off);
    if (n < 0) {
      if (errno == EINTR) {
        if (g_stop) return false;
        continue;
      }
      return false;
    }
    if (n == 0) return false;
    off += static_cast<size_t>(n);
  }
  return true;
}

struct ModelPaths {
  std::string duration_predictor;
  std::string text_encoder;
  std::string vector_estimator;
  std::string vocoder;
  std::string tts_json;
  std::string unicode_indexer;
  std::string voice_style;
};

ModelPaths build_model_paths(const std::string &dir) {
  std::string base = dir;
  while (base.size() > 1 && base.back() == '/') {
    base.pop_back();
  }
  return ModelPaths{
      base + "/duration_predictor.int8.onnx",
      base + "/text_encoder.int8.onnx",
      base + "/vector_estimator.int8.onnx",
      base + "/vocoder.int8.onnx",
      base + "/tts.json",
      base + "/unicode_indexer.bin",
      base + "/voice.bin",
  };
}

const SherpaOnnxOfflineTts *create_tts(const ModelPaths &p, int32_t threads) {
  SherpaOnnxOfflineTtsConfig cfg;
  std::memset(&cfg, 0, sizeof(cfg));
  cfg.model.supertonic.duration_predictor = p.duration_predictor.c_str();
  cfg.model.supertonic.text_encoder = p.text_encoder.c_str();
  cfg.model.supertonic.vector_estimator = p.vector_estimator.c_str();
  cfg.model.supertonic.vocoder = p.vocoder.c_str();
  cfg.model.supertonic.tts_json = p.tts_json.c_str();
  cfg.model.supertonic.unicode_indexer = p.unicode_indexer.c_str();
  cfg.model.supertonic.voice_style = p.voice_style.c_str();
  cfg.model.num_threads = threads;
  cfg.model.debug = 0;
  cfg.model.provider = "cpu";
  cfg.max_num_sentences = 1;
  cfg.silence_scale = 0.2f;
  return SherpaOnnxCreateOfflineTts(&cfg);
}

struct AbortContext {
  int client_fd;
  bool aborted;
};

bool peer_disconnected(int fd) {
  if (fd < 0) return false;
  struct pollfd pfd;
  pfd.fd = fd;
  // Do NOT check POLLRDHUP: the client intentionally half-closes its write end
  // (SHUT_WR) after sending the request while keeping its read end open for PCM.
  // POLLHUP / POLLERR fires only when the client closes the socket (e.g. barge-in).
  pfd.events = POLLHUP | POLLERR;
  pfd.revents = 0;
  int r = poll(&pfd, 1, 0);
  if (r > 0 && (pfd.revents & (POLLHUP | POLLERR))) {
    return true;
  }
  return false;
}

int32_t generation_callback(const float *, int32_t, float, void *arg) {
  auto *ctx = static_cast<AbortContext *>(arg);
  if (g_stop || (ctx && peer_disconnected(ctx->client_fd))) {
    if (ctx) ctx->aborted = true;
    return 0;  // Stop generation immediately on barge-in or shutdown
  }
  return 1;
}

bool synthesize_to_fd(const SherpaOnnxOfflineTts *tts, const Options &opts,
                      const std::string &lang, const std::string &text,
                      int out_fd, bool is_socket) {
  std::string extra_json = "{\"lang\": \"" + sanitize_lang(lang) + "\"}";
  SherpaOnnxGenerationConfig gcfg;
  std::memset(&gcfg, 0, sizeof(gcfg));
  gcfg.silence_scale = 0.2f;
  gcfg.speed = opts.speed;
  gcfg.sid = opts.sid;
  gcfg.num_steps = opts.steps;
  gcfg.extra = extra_json.c_str();

  AbortContext abort_ctx{is_socket ? out_fd : -1, false};
  const SherpaOnnxGeneratedAudio *audio = SherpaOnnxOfflineTtsGenerateWithConfig(
      tts, text.c_str(), &gcfg, generation_callback, &abort_ctx);
  if (!audio) {
    return false;
  }
  bool ok = false;
  if (!abort_ctx.aborted && audio->samples && audio->n > 0) {
    ok = write_all_fd(out_fd, reinterpret_cast<const uint8_t *>(audio->samples),
                      static_cast<size_t>(audio->n) * sizeof(float), is_socket);
  }
  SherpaOnnxDestroyOfflineTtsGeneratedAudio(audio);
  return ok;
}

int run_serve(const Options &opts) {
  if (opts.model_dir.empty()) {
    std::cerr << "hey-computer-tts serve: --model-dir is required\n";
    return 2;
  }

  std::signal(SIGPIPE, SIG_IGN);
  std::signal(SIGINT, handle_signal);
  std::signal(SIGTERM, handle_signal);

  int listen_fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
  if (listen_fd < 0) {
    std::perror("socket");
    return 1;
  }

  struct sockaddr_un addr;
  std::memset(&addr, 0, sizeof(addr));
  addr.sun_family = AF_UNIX;
  if (opts.socket_path.size() >= sizeof(addr.sun_path)) {
    std::cerr << "hey-computer-tts: socket path too long: " << opts.socket_path << "\n";
    close(listen_fd);
    return 2;
  }
  std::strncpy(addr.sun_path, opts.socket_path.c_str(), sizeof(addr.sun_path) - 1);

  unlink(opts.socket_path.c_str());
  mode_t prev_mask = umask(0077);
  int bind_rc = bind(listen_fd, reinterpret_cast<struct sockaddr *>(&addr), sizeof(addr));
  umask(prev_mask);
  if (bind_rc < 0) {
    std::perror("bind");
    close(listen_fd);
    return 1;
  }
  if (listen(listen_fd, 16) < 0) {
    std::perror("listen");
    unlink(opts.socket_path.c_str());
    close(listen_fd);
    return 1;
  }

  const ModelPaths paths = build_model_paths(opts.model_dir);
  const SherpaOnnxOfflineTts *tts = nullptr;
  auto last_activity = std::chrono::steady_clock::now();

  std::cerr << "hey-computer-tts: listening on " << opts.socket_path
            << " (sid=" << opts.sid << ", speed=" << opts.speed
            << ", steps=" << opts.steps << ", threads=" << opts.threads
            << ", idle_timeout=" << opts.idle_timeout_secs << "s)\n";

  while (!g_stop) {
    struct pollfd pfd;
    pfd.fd = listen_fd;
    pfd.events = POLLIN;
    pfd.revents = 0;

    int prc = poll(&pfd, 1, 5000);
    if (prc < 0) {
      if (errno == EINTR) continue;
      std::perror("poll");
      break;
    }

    auto now = std::chrono::steady_clock::now();
    if (prc == 0) {
      if (tts && opts.idle_timeout_secs > 0) {
        auto idle = std::chrono::duration_cast<std::chrono::seconds>(now - last_activity).count();
        if (idle >= opts.idle_timeout_secs) {
          SherpaOnnxDestroyOfflineTts(tts);
          tts = nullptr;
          malloc_trim(0);
          std::cerr << "hey-computer-tts: unloaded Supertonic 3 model after "
                    << idle << "s idle\n";
        }
      }
      continue;
    }

    if (!(pfd.revents & POLLIN)) continue;

    int client_fd = accept4(listen_fd, nullptr, nullptr, SOCK_CLOEXEC);
    if (client_fd < 0) {
      if (errno == EINTR) continue;
      std::perror("accept4");
      continue;
    }

    struct timeval tv;
    tv.tv_sec = 5;
    tv.tv_usec = 0;
    setsockopt(client_fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));

    std::string req;
    req.reserve(512);
    char buf[1024];
    constexpr size_t kMaxReqBytes = 16384;
    while (req.size() < kMaxReqBytes) {
      ssize_t n = recv(client_fd, buf, sizeof(buf), 0);
      if (n < 0) {
        if (errno == EINTR) continue;
        break;
      }
      if (n == 0) break;
      req.append(buf, static_cast<size_t>(n));
      if (req.find('\n') != std::string::npos) break;
    }

    size_t nl = req.find('\n');
    if (nl != std::string::npos) {
      req.resize(nl);
    }

    std::string lang = opts.lang;
    std::string text = req;
    size_t tab = req.find('\t');
    if (tab != std::string::npos) {
      lang = sanitize_lang(req.substr(0, tab));
      text = req.substr(tab + 1);
    }
    text = trim_and_collapse(text);

    if (!text.empty()) {
      if (!tts) {
        auto t0 = std::chrono::steady_clock::now();
        tts = create_tts(paths, opts.threads);
        auto load_ms = std::chrono::duration_cast<std::chrono::milliseconds>(
                           std::chrono::steady_clock::now() - t0)
                           .count();
        if (!tts) {
          std::cerr << "hey-computer-tts: failed to load Supertonic 3 model from "
                    << opts.model_dir << "\n";
          close(client_fd);
          continue;
        }
        std::cerr << "hey-computer-tts: loaded Supertonic 3 model in " << load_ms << " ms\n";
      }

      synthesize_to_fd(tts, opts, lang, text, client_fd, true);
      last_activity = std::chrono::steady_clock::now();
    }

    close(client_fd);
  }

  if (tts) {
    SherpaOnnxDestroyOfflineTts(tts);
    tts = nullptr;
  }
  close(listen_fd);
  unlink(opts.socket_path.c_str());
  return 0;
}

int run_synth(const Options &opts) {
  std::signal(SIGPIPE, SIG_IGN);

  std::string raw;
  char buf[4096];
  while (true) {
    ssize_t n = read(STDIN_FILENO, buf, sizeof(buf));
    if (n < 0) {
      if (errno == EINTR) continue;
      return 1;
    }
    if (n == 0) break;
    raw.append(buf, static_cast<size_t>(n));
  }

  std::string text = trim_and_collapse(raw);
  if (text.empty()) {
    return 0;
  }

  std::string lang = sanitize_lang(opts.lang);

  // Fast path: stream from the warm daemon over Unix socket.
  int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
  if (fd >= 0 && opts.socket_path.size() < sizeof(sockaddr_un::sun_path)) {
    struct sockaddr_un addr;
    std::memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    std::strncpy(addr.sun_path, opts.socket_path.c_str(), sizeof(addr.sun_path) - 1);

    if (connect(fd, reinterpret_cast<struct sockaddr *>(&addr), sizeof(addr)) == 0) {
      std::string payload = lang + "\t" + text + "\n";
      if (!write_all_fd(fd, reinterpret_cast<const uint8_t *>(payload.data()),
                        payload.size(), true)) {
        close(fd);
        return 1;
      }
      shutdown(fd, SHUT_WR);

      uint8_t pcm[16384];
      while (true) {
        ssize_t n = recv(fd, pcm, sizeof(pcm), 0);
        if (n < 0) {
          if (errno == EINTR) continue;
          close(fd);
          return 1;
        }
        if (n == 0) break;
        if (!write_all_fd(STDOUT_FILENO, pcm, static_cast<size_t>(n), false)) {
          close(fd);
          return 0;  // Downstream consumer (ffmpeg/pw-play) closed (e.g. barge-in)
        }
      }
      close(fd);
      return 0;
    }
    close(fd);
  }

  // Fallback: direct local synthesis if the warm daemon is stopped.
  if (opts.model_dir.empty()) {
    std::cerr << "hey-computer-tts synth: daemon unreachable at " << opts.socket_path
              << " and no --model-dir fallback provided\n";
    return 1;
  }

  ModelPaths paths = build_model_paths(opts.model_dir);
  const SherpaOnnxOfflineTts *tts = create_tts(paths, opts.threads);
  if (!tts) {
    std::cerr << "hey-computer-tts synth: failed to initialize local Supertonic 3 model\n";
    return 1;
  }
  bool ok = synthesize_to_fd(tts, opts, lang, text, STDOUT_FILENO, false);
  SherpaOnnxDestroyOfflineTts(tts);
  return ok ? 0 : 1;
}

void print_usage() {
  std::cerr << "Usage:\n"
            << "  hey-computer-tts serve --model-dir <dir> [--socket <path>] "
               "[--sid 5] [--speed 1.12] [--steps 8] [--threads 4] [--idle-timeout-secs 300]\n"
            << "  hey-computer-tts synth [--socket <path>] [--lang en|de] "
               "[--model-dir <fallback-dir>] [--sid 5] [--speed 1.12] [--steps 8] [--threads 4]\n";
}

}  // namespace

int main(int argc, char **argv) {
  if (argc < 2) {
    print_usage();
    return 2;
  }

  Options opts;
  opts.mode = argv[1];
  opts.socket_path = default_socket_path();

  for (int i = 2; i < argc; ++i) {
    std::string arg = argv[i];
    auto need_val = [&](const char *flag) -> const char * {
      if (i + 1 >= argc) {
        std::cerr << "Missing value for " << flag << "\n";
        std::exit(2);
      }
      return argv[++i];
    };
    if (arg == "--socket") {
      opts.socket_path = need_val("--socket");
    } else if (arg == "--model-dir") {
      opts.model_dir = need_val("--model-dir");
    } else if (arg == "--lang") {
      opts.lang = need_val("--lang");
    } else if (arg == "--sid") {
      opts.sid = std::atoi(need_val("--sid"));
    } else if (arg == "--speed") {
      opts.speed = std::strtof(need_val("--speed"), nullptr);
    } else if (arg == "--steps") {
      opts.steps = std::atoi(need_val("--steps"));
    } else if (arg == "--threads") {
      opts.threads = std::atoi(need_val("--threads"));
    } else if (arg == "--idle-timeout-secs") {
      opts.idle_timeout_secs = std::atoll(need_val("--idle-timeout-secs"));
    } else if (arg == "-h" || arg == "--help") {
      print_usage();
      return 0;
    } else {
      std::cerr << "Unknown option: " << arg << "\n";
      print_usage();
      return 2;
    }
  }

  if (opts.mode == "serve") {
    return run_serve(opts);
  }
  if (opts.mode == "synth") {
    return run_synth(opts);
  }

  print_usage();
  return 2;
}
