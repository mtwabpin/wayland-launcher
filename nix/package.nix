# The launcher, in two steps, because compiling GPUI takes about 20 minutes. The first step compiles only GPUI and what it needs, a fixed
# package without our code (nix/gpui). The second compiles everything else.
{ lib, name, stdenv, glibc, makeRustPlatform, newerRust, runtimeLibs, pkg-config, cmake, zstd, libxkbcommon, fontconfig, freetype, wayland }:
let
  # GPUI 0.3 needs Rust 1.100. Everything the programs link or load is from the system's nixpkgs.
  rustPlatform = makeRustPlatform { inherit (newerRust) cargo rustc; };

  settings = {
    # Cargo runs a build script again when its files are newer than its last result, and Nix has just copied them.
    prePatch = ''find "$cargoDepsCopy" -exec touch -h -d @1 {} +'';
    dontCargoUseSystemLibs = true; # SQLite as its crate brings it, like in the dev shell
    doCheck = false; # tests run in the dev shell: cargo test, tools/e2e
  };
  common = settings // {
    nativeBuildInputs = [ pkg-config cmake zstd ];
    buildInputs = [ libxkbcommon fontconfig freetype wayland ];
    dontUseCmakeConfigure = true;
  };
  ours = {
    inherit ((lib.importTOML ../Cargo.toml).workspace.package) version;
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [ ../Cargo.toml ../Cargo.lock ../crates ];
    };
    cargoLock.lockFile = ../Cargo.lock;
  };

  gpui = rustPlatform.buildRustPackage (common // {
    pname = "gpui-step";
    version = "0";
    src = ./gpui;
    cargoLock.lockFile = ./gpui/Cargo.lock;
    buildPhase = "cargo build --release --frozen -j $NIX_BUILD_CORES";
    # Since 1.100 Cargo keeps everything it makes for a package in build/<package>.
    installPhase = ''
      cd target/release/build
      rm -r gpui-step
      tar -c . | zstd -T$NIX_BUILD_CORES > $out
    '';
    dontFixup = true;
  });

  # Runs plugins in a sandbox. Linked statically, so that the sandbox needs no libraries from outside.
  worker = rustPlatform.buildRustPackage (settings // ours // {
    pname = "${name}-worker";
    RUSTFLAGS = "-C target-feature=+crt-static -L native=${glibc.static}/lib";
    buildPhase = "cargo build --release --frozen --target ${stdenv.hostPlatform.rust.rustcTarget} -p launcher-worker -j $NIX_BUILD_CORES";
    installPhase = "install -Dm755 target/*/release/launcher-worker $out/bin/${name}-worker";
  });
in
rustPlatform.buildRustPackage (common // ours // {
  pname = name;
  # The wallpaper in a call of its own: together, Cargo would give the libraries under GPUI its features too, and compile GPUI again.
  buildPhase = ''
    runHook preBuild
    mkdir -p target/release/build
    tar -xf ${gpui} -C target/release/build
    cargo build --release --frozen -p launcher-cli -p launcher-ui -j $NIX_BUILD_CORES
    cargo build --release --frozen -p launcher-wallpaper -j $NIX_BUILD_CORES
    runHook postBuild
  '';
  # The programs look for each other in one folder.
  installPhase = ''
    runHook preInstall
    install -Dm755 target/release/launcher $out/bin/${name}
    install -Dm755 target/release/launcher-ui $out/bin/${name}-ui
    install -Dm755 target/release/launcher-wallpaper $out/bin/${name}-wallpaper
    install -Dm755 -t $out/bin ${worker}/bin/${name}-worker
    mkdir -p $out/share/${name}
    install -Dm644 crates/ui/fonts/OFL.txt -t $out/share/licenses/${name}/fonts
    # The plugins that come with it. It looks for them from its own program on, and the user adds the ones to use.
    cp -r ${../plugins} $out/share/${name}/plugins
    runHook postInstall
  '';
  # Libraries opened at run time are found through the program itself. A wrapper that sets LD_LIBRARY_PATH would hand it on
  # to every app the launcher starts.
  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/${name}-ui $out/bin/${name}-wallpaper
  '';
  passthru = { inherit gpui worker; };
  meta = {
    description = "Keyboard-first launcher for Wayland: apps, commands and a lasting log";
    license = with lib.licenses; [ gpl3Plus ofl mit ]; # ours, the fonts, and the shaders with their notice in each file
    platforms = [ "x86_64-linux" ];
    mainProgram = name;
  };
})
