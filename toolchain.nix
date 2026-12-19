# Toolchain cross-compile Windows dari WSL/NixOS.
let
  pkgs = (builtins.getFlake "nixpkgs").legacyPackages.x86_64-linux;
  fenix = (builtins.getFlake "github:nix-community/fenix").packages.x86_64-linux;
  cross = pkgs.pkgsCross.mingwW64;
  rust = fenix.combine [
    fenix.stable.cargo
    fenix.stable.rustc
    fenix.stable.clippy
    fenix.stable.rustfmt
    fenix.targets.x86_64-pc-windows-gnu.stable.rust-std
  ];
in
pkgs.buildEnv {
  name = "wictop-toolchain";
  paths = [ rust cross.stdenv.cc ];
  postBuild = "ln -s ${cross.windows.pthreads} $out/pthreads";
}
