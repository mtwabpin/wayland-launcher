# Three builds of one crate:
#   worker          the real worker: static, always fully sandboxed
#   worker-dynamic  the same, dynamically linked, only to compare start-up time
#   worker-hostile  test build: scripts can run native code and layers can be switched off. Never ship it.
# and worker-lab, which runs the tests and measurements:  worker-lab test | bench | run <script>
{ lib, rustPlatform, stdenv, glibc, runtimeLibs ? [ ] }:

rustPlatform.buildRustPackage {
  pname = "worker-spike";
  version = "0.0.0";
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./src ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  buildPhase = ''
    runHook preBuild
    target=${stdenv.hostPlatform.rust.rustcTarget}
    build() { cargo build --release --frozen --target $target -j $NIX_BUILD_CORES "$@"; }
    built=target/$target/release
    mkdir bin

    build --bin worker
    cp $built/worker bin/worker-dynamic
    build --features hostile --bin worker-lab
    cp $built/worker-lab bin/

    export RUSTFLAGS="-C target-feature=+crt-static -L native=${glibc.static}/lib"
    build --features hostile --bin worker
    cp $built/worker bin/worker-hostile
    build --bin worker
    cp $built/worker bin/worker
    runHook postBuild
  '';

  # The tests need user namespaces, which the build sandbox does not offer. Run `worker-lab test` instead.
  doCheck = false;

  installPhase = ''
    runHook preInstall
    install -Dm755 -t $out/bin bin/*
    runHook postInstall
  '';

  meta = {
    description = "Sandboxed Lua and JavaScript plugin workers, with their hostile tests (milestone 0 prototype)";
    license = lib.licenses.gpl3Plus;
    mainProgram = "worker-lab";
  };
}
