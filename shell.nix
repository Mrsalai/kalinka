{
  pkgs ? null,
}:
(import ./default.nix { inherit pkgs; }).devShell
