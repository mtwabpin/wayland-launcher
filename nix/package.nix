# The launcher, in two steps, because compiling GPUI takes about 20 minutes. The first step compiles GPUI and what it needs, and is done
# again only when that changes (nix/gpui.nix).
{ lib, runCommand, writeText, name, makeRustPlatform, newerRust, runtimeLibs, pkg-config, cmake, zstd, libxkbcommon, fontconfig, freetype, wayland }:
let
  # Crate and program, all in one folder: `launcher start` looks for launcher-ui beside itself.
  # Still to come, each with one line here: the wallpaper and the plugin worker.
  programs = {
    launcher-cli = name;
    launcher-ui = "${name}-ui";
  };

  # GPUI 0.3 needs Rust 1.100. Everything the programs link or load is from the system's nixpkgs.
  rustPlatform = makeRustPlatform { inherit (newerRust) cargo rustc; };
  workspace = lib.importTOML ../Cargo.toml;

  # The same in both steps, or Cargo compiles GPUI again.
  common = {
    nativeBuildInputs = [ pkg-config cmake zstd ];
    buildInputs = [ libxkbcommon fontconfig freetype wayland ];
    dontUseCmakeConfigure = true;
    # Cargo runs a build script again when its files are newer than its last result, and Nix has just copied them.
    prePatch = ''find "$cargoDepsCopy" -exec touch -h -d @1 {} +'';
    doCheck = false; # tests run in the dev shell: cargo test, tools/e2e
  };

  gpuiStep = import ./gpui.nix { inherit lib runCommand writeText workspace; root = ../.; programs = lib.attrNames programs; };
  gpui = rustPlatform.buildRustPackage (common // {
    pname = "${name}-gpui";
    version = "0";
    src = gpuiStep.source;
    cargoLock.lockFileContents = gpuiStep.lock;
    buildPhase = "cargo build --release --offline -j $NIX_BUILD_CORES";
    # Since 1.100 Cargo keeps everything it makes for a package in build/<package>.
    installPhase = ''
      cd target/release/build
      rm -r gpui-step
      tar -c . | zstd -T$NIX_BUILD_CORES > $out
    '';
    dontFixup = true;
  });
in
rustPlatform.buildRustPackage (common // {
  pname = name;
  inherit (workspace.workspace.package) version;
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [ ../Cargo.toml ../Cargo.lock ../crates ];
  };
  cargoLock.lockFile = ../Cargo.lock;
  dontCargoUseSystemLibs = true; # SQLite as the crate brings it, like in the dev shell
  buildPhase = ''
    runHook preBuild
    mkdir -p target/release/build
    tar -xf ${gpui} -C target/release/build
    cargo build --release --frozen ${toString (map (p: "-p ${p}") (lib.attrNames programs))} -j $NIX_BUILD_CORES
    runHook postBuild
  '';
  installPhase = ''
    runHook preInstall
    for p in ${toString (lib.attrValues programs)}; do install -Dm755 -t $out/bin target/release/$p; done
    install -Dm644 crates/ui/fonts/OFL.txt -t $out/share/licenses/${name}/fonts
    runHook postInstall
  '';
  # Libraries opened at run time are found through the program itself. A wrapper that sets LD_LIBRARY_PATH would hand it on
  # to every app the launcher starts.
  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/${name}-ui
  '';
  passthru = { inherit gpui; };
  meta = {
    description = "Keyboard-first launcher for Wayland: apps, commands and a lasting log";
    license = with lib.licenses; [ gpl3Plus ofl ]; # ours, and the fonts in the window program
    platforms = [ "x86_64-linux" ];
    mainProgram = name;
  };
})
