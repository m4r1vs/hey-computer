# Operating the server

`~/NixConfig` (`github:m4r1vs/NixConfig`, branch `main`) consumes this repository as the flake
input `hey-computer`. The central server is `brainix`, a NixOS VM on GCP with 2 vCPUs
(`hosts/brainix/{default,hey-computer}.nix`); the workstations run host nodes
(`home-manager/modules/hey-computer.nix`). `comin` on brainix polls NixConfig `main` and activates
what it finds.

`ssh brainix` goes through IAP and needs `gcloud` from NixConfig's dev shell. Always run it as
`(cd ~/NixConfig && nix develop -c ssh brainix '…')`: the dev shell installs git hooks into the
directory it is started in, which must not be this repository.

## Deploy

Never let brainix compile. Build its system on an `x86_64-linux` workstation and copy it over
before pushing NixConfig, so that comin finds every store path and switches in seconds.

```sh
# after `nix flake check`, a commit and a push here:
cd ~/NixConfig
nix flake update hey-computer
nix build .#nixosConfigurations.brainix.config.system.build.toplevel --out-link /tmp/brainix-toplevel
nix develop -c nix copy --no-check-sigs --to ssh-ng://brainix /tmp/brainix-toplevel
rm -f /tmp/brainix-toplevel
git add flake.lock && git commit -m "flake(hey-computer): bump" && git push origin main
nix develop -c ssh brainix 'sudo comin fetch && comin status'   # optional: activate now
```

The server and the nodes refuse fields they do not know, so the order matters when a release
changes what they send each other. A new field in `NodeCapabilities` needs the server first: an
older server drops the whole presence of a node that sends it. A new field in `NodePresentation`
needs the nodes first: an older node drops the notification. A release with both goes out in two
steps.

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
