# Compiles the dependencies of a `buildRustPackage` package in a derivation of their own (`build`), so
# that a change to our code compiles only our crates (`use`). Nothing that gets installed refers to
# that derivation, `passthru.cargoArtifacts` of the package, so a binary cache has to pin it to keep it.
{
  lib,
  stdenv,
  zstd,
  # Sources of the workspace, for its manifests
  root,
}: let
  manifest = lib.importTOML (root + "/Cargo.toml");
  members = manifest.workspace.members or [];
  names = [manifest.package.name] ++ map (m: (lib.importTOML (root + "/${m}/Cargo.toml")).package.name) members;

  manifests = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions (
      [(root + "/Cargo.toml") (root + "/Cargo.lock")]
      ++ map (m: root + "/${m}/Cargo.toml") members
    );
  };
  libs = ["src/lib.rs"] ++ map (m: "${m}/src/lib.rs") members;
  bins = map (bin: bin.path) manifest.bin;

  # Cargo takes a dependency for changed when its sources have another path or are newer. So they are
  # read from the store, where both are fixed, and not from a copy in the build directory, whose name
  # is random on macOS. The binaries must not mention that path, or they would depend on all sources
  # (`disallowedReferences` checks it).
  common = package:
    package.overrideAttrs (old: {
      nativeBuildInputs = old.nativeBuildInputs ++ [zstd];
      # Relative to the source; keeps `cargoSetupHook` from copying
      cargoVendorDir = "../cargo-vendor-dir";
      postUnpack = ''
        ln -s "$cargoDeps" cargo-vendor-dir
        ${old.postUnpack or ""}
      '';
      postPatch = ''
        ${old.postPatch or ""}
        mkdir -p .cargo
        cat >>.cargo/config.toml <<EOF
        [source.vendored-sources]
        directory = "$cargoDeps"
        [target.${stdenv.hostPlatform.rust.rustcTargetSpec}]
        rustflags = ["--remap-path-prefix=$cargoDeps=/cargo-vendor-dir"]
        EOF
      '';
    });
in {
  build = package:
    (common package).overrideAttrs (old: {
      pname = "${old.pname}-deps";
      src = manifests;
      outputs = ["out"];
      # The manifests alone are no package, and the paths they name have to exist
      postPatch =
        old.postPatch
        + ''
          for file in ${lib.escapeShellArgs (libs ++ bins)}; do mkdir -p "$(dirname "$file")"; done
          touch ${lib.escapeShellArgs libs}
          for file in ${lib.escapeShellArgs bins}; do echo 'fn main() {}' >"$file"; done
        '';
      preBuild = "";
      # `cargo test` only has to compile here
      cargoTestFlags = (old.cargoTestFlags or []) ++ ["--no-run"];
      # Without the stubs: by their times cargo could take one for the real crate.
      installPhase = ''
        runHook preInstall
        for profile in dev release; do
          for target in "" target/*-*-*/; do
            cargo clean --offline --profile "$profile" ''${target:+--target "$(basename "$target")"} \
              ${lib.concatMapStringsSep " " (name: "-p ${name}") names}
          done
        done
        mkdir -p $out
        tar --sort=name --mtime=@1 --owner=0 --group=0 --numeric-owner -c target |
          zstd -T"$NIX_BUILD_CORES" -6 -o $out/target.tar.zst
        runHook postInstall
      '';
      postInstall = "";
      postFixup = "";
      dontFixup = true;
      meta = {};
    });

  # `cargo` finds the artifacts fresh only if it is called with the same profile, target and
  # features as in the package they were built from.
  use = cargoArtifacts: package:
    (common package).overrideAttrs (old: {
      # All files get one time, because cargo also compiles again what is older than its dependency
      postConfigure =
        (old.postConfigure or "")
        + ''
          zstd -dc ${cargoArtifacts}/target.tar.zst | tar -x
          # Copies that build scripts made of read-only files of the store, in case one runs again
          chmod -R u+w target
          stamp=$(mktemp)
          find target -type f -exec touch -r "$stamp" {} +
        '';
      disallowedReferences = (old.disallowedReferences or []) ++ [old.cargoDeps];
      passthru = (old.passthru or {}) // {inherit cargoArtifacts;};
    });
}
