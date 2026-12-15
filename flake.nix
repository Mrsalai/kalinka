{
  description = "VODKA — high-performance Windows D3D12 Xbox Series compatibility layer and desktop launcher";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
      };
      outputs = import ./nix {
        inherit pkgs;
        sourceCommit = self.rev or self.dirtyRev or "unknown";
      };
    in
    {
      packages.${system} = outputs.packages;
      apps.${system} = outputs.apps;
      devShells.${system}.default = outputs.devShell;
      checks.${system} = outputs.checks;
      formatter.${system} = outputs.formatter;
    };
}
