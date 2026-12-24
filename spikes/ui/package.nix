{ lib, pkgs, runCommand, patchelf, runtimeLibs, pkg-config, cmake, libxkbcommon, fontconfig, freetype, wayland }:
let
  # GPUI 0.3 needs Rust 1.100 (std::mem::DropGuard) and the flake's nixpkgs has 1.99.1. Only the compiler comes from
  # this newer revision, everything the program links or loads is still the system's.
  newer = import (builtins.fetchTarball {
    url = "https://github.com/NixOS/nixpkgs/archive/a9e9ea4fb7bfe099fbe8afef255d5b60ac9e2b59.tar.gz";
    sha256 = "sha256-9xuACRP7ScvkRB0bji1Y5egQVZ0fhtrYpnKnKHVKnPM=";
  }) { inherit (pkgs.stdenv.hostPlatform) system; };
  rustPlatform = pkgs.makeRustPlatform { inherit (newer) cargo rustc; };
  programs = rustPlatform.buildRustPackage {
    pname = "ui-spike";
    version = "0.0.0";
    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./src ./shaders ];
    };
    cargoLock.lockFile = ./Cargo.lock;
    nativeBuildInputs = [ pkg-config cmake ];
    buildInputs = [ libxkbcommon fontconfig freetype wayland ];
    dontUseCmakeConfigure = true;

    # The two backends are two versions of the same crates, so Cargo has to build them one after the other. They share the rest.
    buildPhase = ''
      runHook preBuild
      export CARGO_BUILD_JOBS=$NIX_BUILD_CORES
      cargo build --offline --release --features standard --bin ui-standard --bin ui-testkit
      cargo build --offline --release --features fast --bin ui-fast
      runHook postBuild
    '';
    doCheck = false;
    installPhase = ''
      runHook preInstall
      install -Dm755 -t $out/bin target/release/ui-standard target/release/ui-fast target/release/ui-testkit
      runHook postInstall
    '';
    # Libraries opened at run time are found through the program itself. A wrapper that sets LD_LIBRARY_PATH would cost
    # start-up time and hand that variable on to everything a launcher starts.
    postFixup = ''
      patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/ui-standard $out/bin/ui-fast
    '';
    meta.mainProgram = "ui-fast";
  };
in
# The test tool opens libwayland at run time too. Patched in a step of its own, because any change to the step above
# compiles GPUI again, which takes 20 minutes.
runCommand "ui-spike" { nativeBuildInputs = [ patchelf ]; meta.mainProgram = "ui-fast"; } ''
  cp -r ${programs} $out
  chmod -R u+w $out
  patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/ui-testkit
''
