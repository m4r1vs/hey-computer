# nix/

- Format with `alejandra -q flake.nix nix/*.nix`.
- `home-manager.nix` and `nixos-server.nix` render `settings` to TOML and check it at build time
  with the package's own `hey-computer debug config`, so an unknown key fails the build.
- `module-check.nix` and `nixos-server-check.nix` evaluate good and deliberately bad
  configurations (`checks.module`, `checks.nixos-server-module`). A new assertion gets a bad case.
- The source filesets in `flake.nix` and `android.nix` list only what a build reads, so a change
  to documentation rebuilds nothing. Keep it that way when adding a directory.
- NixConfig's CI finds the server, the Android release and the `-deps` of `cargo-artifacts.nix` by
  their derivation names (`ci/build-host.sh` there). Change a `pname` in both, or CI compiles far
  more than it has to.
- The Android SDK is unfree and stays inside `pkgsAndroidFor`: `nix flake check` and the default
  dev shell must work without unfree packages.
- `NoNewPrivileges` on the services is not a sandbox (README, "Permission model"). Do not write an
  option description that suggests it is.
