{
  system ? builtins.currentSystem,
  pkgs ? null,
  sourceCommit ? (
    if builtins.pathExists ./.git then
      let
        git = builtins.fetchGit { url = ./.; };
      in
      git.rev or git.dirtyRev or "unknown"
    else
      "unknown"
  ),
}:
let
  lock = builtins.fromJSON (builtins.readFile ./flake.lock);
  fetch =
    node:
    let
      locked = lock.nodes.${node}.locked;
    in
    builtins.fetchTarball {
      url = "https://github.com/${locked.owner}/${locked.repo}/archive/${locked.rev}.tar.gz";
      sha256 = locked.narHash;
    };
  resolvedPkgs =
    if pkgs != null then
      pkgs
    else
      import (fetch "nixpkgs") {
        inherit system;
        overlays = [ (import (fetch "rust-overlay")) ];
      };
  result = import ./nix {
    pkgs = resolvedPkgs;
    inherit sourceCommit;
  };
in
result.packages
// {
  inherit (result)
    apps
    checks
    devShell
    formatter
    ;
}
