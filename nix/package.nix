# The launcher, in steps, because compiling GPUI takes about 20 minutes. The first step compiles what others wrote, and is done again only
# when a dependency changes (nix/dependencies.nix). Then come our crates, and the plugin worker, which is linked in another way.
{ lib, runCommand, writeText, name, makeRustPlatform, newerRust, runtimeLibs, pkg-config, cmake, zstd, glibc, stdenv
, libxkbcommon, fontconfig, freetype, wayland }:
let
  # Crate and program, all in one folder with the worker: they look for each other there.
  # Still to come, with one line here: launcher-wallpaper = "${name}-wallpaper";
  programs = {
    launcher-cli = name;
    launcher-ui = "${name}-ui";
  };

  # GPUI 0.3 needs Rust 1.100. Everything the programs link or load is from the system's nixpkgs.
  rustPlatform = makeRustPlatform { inherit (newerRust) cargo rustc; };
  workspace = lib.importTOML ../Cargo.toml;
  inherit (workspace.workspace.package) version;
  source = crates: lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions ([ ../Cargo.toml ../Cargo.lock ] ++ crates);
  };
  # Crates that bring C code, such as SQLite, compile their own copy, like in the dev shell. Tests run there too: cargo test, tools/e2e.
  settings = { dontCargoUseSystemLibs = true; doCheck = false; };

  # The same in the first two steps, or Cargo compiles GPUI again.
  common = settings // {
    nativeBuildInputs = [ pkg-config cmake zstd ];
    buildInputs = [ libxkbcommon fontconfig freetype wayland ];
    dontUseCmakeConfigure = true;
    # Cargo runs a build script again when its files are newer than its last result, and Nix has just copied them.
    prePatch = ''find "$cargoDepsCopy" -exec touch -h -d @1 {} +'';
  };

  others = import ./dependencies.nix { inherit lib runCommand writeText workspace; root = ../.; programs = lib.attrNames programs; };
  dependencies = rustPlatform.buildRustPackage (common // {
    pname = "${name}-dependencies";
    version = "0";
    src = others.source;
    cargoLock.lockFileContents = others.lock;
    buildPhase = "cargo build --release --offline -j $NIX_BUILD_CORES";
    # Since 1.100 Cargo keeps everything it makes for a package in build/<package>.
    installPhase = ''
      cd target/release/build
      rm -r ${others.package}
      tar -c . | zstd -T$NIX_BUILD_CORES > $out
    '';
    dontFixup = true;
  });

  # Linked statically, which halves the time it takes to start. It is started for every run of a plugin.
  worker = rustPlatform.buildRustPackage (settings // {
    pname = "${name}-worker";
    inherit version;
    src = source [ ../crates/core ../crates/plugins ];
    cargoLock.lockFile = ../Cargo.lock;
    RUSTFLAGS = "-C target-feature=+crt-static -L native=${glibc.static}/lib";
    # Offline but not frozen: the other crates of the workspace are not here, and Cargo takes them out of its list.
    buildPhase = "cargo build --release --offline --target ${stdenv.hostPlatform.rust.rustcTarget} -p launcher-plugins --bin launcher-worker -j $NIX_BUILD_CORES";
    installPhase = "install -Dm755 target/*/release/launcher-worker $out/bin/${name}-worker";
  });
in
rustPlatform.buildRustPackage (common // {
  pname = name;
  inherit version;
  src = source [ ../crates ];
  cargoLock.lockFile = ../Cargo.lock;
  buildPhase = ''
    runHook preBuild
    mkdir -p target/release/build
    tar -xf ${dependencies} -C target/release/build
    cargo build --release --frozen ${toString (map (p: "-p ${p}") (lib.attrNames programs))} -j $NIX_BUILD_CORES
    runHook postBuild
  '';
  installPhase = ''
    runHook preInstall
    install -Dm755 -t $out/bin ${worker}/bin/* ${toString (map (p: "target/release/${p}") (lib.attrValues programs))}
    install -Dm644 crates/ui/fonts/OFL.txt -t $out/share/licenses/${name}/fonts
    runHook postInstall
  '';
  # Libraries opened at run time are found through the program itself. A wrapper that sets LD_LIBRARY_PATH would hand it on
  # to every app the launcher starts.
  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/${name}-ui
  '';
  passthru = { inherit dependencies worker; };
  meta = {
    description = "Keyboard-first launcher for Wayland: apps, commands and a lasting log";
    license = with lib.licenses; [ gpl3Plus ofl ]; # ours, and the fonts in the window program
    platforms = [ "x86_64-linux" ];
    mainProgram = name;
  };
})
