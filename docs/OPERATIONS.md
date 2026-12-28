# Operating the server

`~/NixConfig` (`github:m4r1vs/NixConfig`, branch `main`) consumes this repository as the flake
input `hey-computer`. The central server is `brainix`, a NixOS VM on GCP with 2 vCPUs
(`hosts/brainix/{default,hey-computer}.nix`); the workstations run host nodes
(`home-manager/modules/hey-computer.nix`). NixConfig's CI builds brainix's system on every push to
`main`, uploads it to a private Nix cache and then writes its store path to the branch
`deploy-brainix`. `comin` on brainix follows that branch and only downloads the path.

`ssh brainix` goes through IAP and needs `gcloud` from NixConfig's dev shell. Always run it as
`(cd ~/NixConfig && nix develop -c ssh brainix '…')`: the dev shell installs git hooks into the
directory it is started in, which must not be this repository.

## Deploy

NixConfig updates its flake inputs every night (01:23 or 02:23 in Berlin), and with them whatever is
on `master` here goes live once it has built. To deploy right away, update the flake input in NixConfig
and push that, the rest happens by itself. Nothing has to be built or copied to brainix by hand.

```sh
# after `nix flake check`, a commit and a push here:
cd ~/NixConfig
nix flake update hey-computer
git add flake.lock && git commit -m "flake(hey-computer): bump" && git push origin main
gh run watch                                  # optional: the build
nix develop -c ssh brainix 'comin status'     # optional: the activation
```

brainix downloads the finished system and switches. If the build fails, `deploy-brainix` stays where
it is and brainix keeps running what it has. Never let brainix compile: do not move `deploy-brainix`
by hand. `nixos-modules/server/docs/BRAINIX.md` in NixConfig says what to do when GitHub Actions
or the cache is down.

The server and the nodes refuse fields they do not know, so the order matters when a release
changes what they send each other. A new field in `NodeCapabilities` needs the server first: an
older server drops the whole presence of a node that sends it. A new field in `NodePresentation`
needs the nodes first: an older node drops the notification. A release with both goes out in two
steps.

A push to NixConfig `main` deploys the server without asking, and so does the nightly update. When
the nodes have to go first, keep the change off `master` until the workstations run it: `rebuild`
them with `nix flake update hey-computer --override-input hey-computer github:m4r1vs/hey-computer/<branch>`
in NixConfig, without pushing that lock.

A release that raises `DB_SCHEMA_VERSION` (`src/store.rs`) changes `history.db` when the daemon first
starts, and an older daemon refuses the database from then on: going back to an older system then
needs the old file. So copy it before the change can reach `master`, since the nightly update takes
it from there:

```sh
cd ~/NixConfig && nix develop -c ssh brainix \
  "sudo sqlite3 /var/lib/hey-computer/state/history.db \".backup '/var/lib/hey-computer/state/history-v<old version>.db'\""
```

## The Android app

`services.hey-computer.android` publishes the app at `https://<dashboard host>/pair`, the address
in the dashboard's QR code. The unsigned APK is built by NixConfig's CI and is part of brainix's
system, so the deploy above brings it along. On brainix `hey-computer-apk-sign.service` signs it at
boot and whenever the APK changes, and publishes it as `/var/lib/hey-computer-apk/hey-computer.apk`
with its SHA-256 next to it.

Enrolled phones compare that hash with their own APK and install the published one by themselves
(`android/README.md`, "Updates"). So a push to NixConfig `main` also changes the app on the phones, and
so does going back to an older system. Signing the same APK again gives the same hash and no update.

When signing fails, the alert fires, the switch (and comin) reports a failed unit, and the last
published APK stays online. If there never was one, the download is a 404. The journal has the
reason:

```sh
(cd ~/NixConfig && nix develop -c ssh brainix \
  'sudo -n journalctl -u hey-computer-apk-sign.service -n 30 --no-pager')
```

- `Failed to set up credentials`: a key file is missing, look at the agenix paths.
- `keystore password was incorrect`: the two `.age` files do not belong together.
- `not published: certificate SHA-256 …`: it is another key than `certFingerprints` says. Do not
  just add the new fingerprint: Android refuses such an update over the installed app.

A changed key file alone does not start the unit. After fixing one:
`sudo systemctl restart hey-computer-apk-sign.service`.

### Put the signing key into the NixOS configuration

Once, by the owner and not by an agent. `<name>` stands for the names you choose, `KEYSTORE` and
`PASSFILE` for the paths `android-keystore-init` uses (`android/README.md`). The files reach
`agenix` on stdin, so nothing secret gets into the store, git, a log or the shell's history.

```sh
# in secrets.nix first:  "<name>-keystore.age".publicKeys = [<owner> <server>];  same for -pass
cd <NixOS configuration>/secrets
agenix -e <name>-keystore.age < "$KEYSTORE"
agenix -e <name>-pass.age     < "$PASSFILE"
# compare by hash, never print either file; the same for the passphrase:
agenix -d <name>-keystore.age | sha256sum; sha256sum < "$KEYSTORE"
git status --short    # only secrets.nix and the two .age files
```

Leave owner and mode of both `age.secrets` at agenix's default, root and `0400`: the `hey-computer`
user runs commands for the agent and must not read them. Then set `keystoreFile` and
`keystorePasswordFile` to their `.path`, and `certFingerprints` to what follows `SHA256:` in what
`android-keystore-init` prints. Never write a Nix path to the plaintext files or read them with
`builtins.readFile`: both copy them into the store, which everyone can read.

## Inspect a thread

From any enrolled workstation:

```sh
hey-computer tasks show <id> --json     # request, answer, session_id, status_notes, origin_host
hey-computer history --no-threads --all --include-hidden --json -n 60
hey-computer server audit --limit 50    # metadata only
# what the server had this host's node execute (first word and a hash, never the command):
journalctl --user -u hey-computer-node.service --since "1 hour ago" --no-pager | grep "conversation_id=<id>"
```

On brainix, read-only. The state is `/var/lib/hey-computer/state/` and belongs to the service
user, hence `sudo -n`:

```sh
(cd ~/NixConfig && nix develop -c ssh brainix \
  'sudo -n sqlite3 -readonly -json /var/lib/hey-computer/state/history.db \
   "SELECT * FROM turns WHERE conversation_id=<id> ORDER BY id;"')

# the agent's full transcript of a turn, by the turn's session_id:
(cd ~/NixConfig && nix develop -c ssh brainix \
  'sudo -n cat /var/lib/hey-computer/state/agy/antigravity-cli/brain/<session_id>/.system_generated/logs/transcript_full.jsonl') \
  > /tmp/thread_<id>.jsonl

(cd ~/NixConfig && nix develop -c ssh brainix \
  'sudo -n journalctl -u hey-computer.service --since "1 hour ago" --no-pager')
```

The transcript has the model's thinking and every tool call with its arguments and result; large
tool outputs are next to it in `…/.system_generated/steps/<N>/output.txt`. brainix has no Python on
root's PATH: copy the file and read it with `jq` locally. Never commit or paste a transcript, this
repository is public.
