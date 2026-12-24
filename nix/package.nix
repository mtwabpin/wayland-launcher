# The launcher, in two steps, because compiling GPUI takes about 20 minutes. The first step compiles only what others wrote, with
# empty files in place of our code. It is built again when a Cargo.toml or Cargo.lock changes, not when our code does.
{ lib, name, makeRustPlatform, newerRust, runtimeLibs, pkg-config, cmake, zstd, libxkbcommon, fontconfig, freetype, wayland, libglvnd }:
let
  # GPUI 0.3 needs Rust 1.100. Everything the programs link or load is from the system's nixpkgs.
  rustPlatform = makeRustPlatform { inherit (newerRust) cargo rustc; };
  root = ../.;
  programs = [ name "${name}-ui" "${name}-wallpaper" ];

  readDir = dir: if builtins.pathExists dir then builtins.readDir dir else { };
  crates = lib.filter (c: builtins.pathExists (root + "/${c}/Cargo.toml"))
    (map (c: "crates/${c}") (lib.attrNames (readDir (root + "/crates"))));
  # Every file that makes Cargo see a library, a program or a build script.
  roots = lib.concatMap (c: lib.filter (f: builtins.pathExists (root + "/${f}")) (
    map (f: "${c}/${f}") [ "build.rs" "src/lib.rs" "src/main.rs" ]
    ++ lib.concatMap (b: [ "${c}/src/bin/${b}/main.rs" ] ++ lib.optional (lib.hasSuffix ".rs" b) "${c}/src/bin/${b}")
      (lib.attrNames (readDir (root + "/${c}/src/bin")))
  )) crates;
  own = map (c: (lib.importTOML (root + "/${c}/Cargo.toml")).package.name) crates;

  source = files: lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions (map (f: root + "/${f}") ([ "Cargo.toml" "Cargo.lock" ] ++ files));
  };

  common = {
    inherit ((lib.importTOML ../Cargo.toml).workspace.package) version;
    cargoLock.lockFile = ../Cargo.lock;
    nativeBuildInputs = [ pkg-config cmake zstd ];
    buildInputs = [ libxkbcommon fontconfig freetype wayland libglvnd ];
    dontUseCmakeConfigure = true;
    # Cargo runs a build script again when its files are newer than its last result, and Nix has just copied them.
    prePatch = ''find "$cargoDepsCopy" -exec touch -h -d @1 {} +'';
    # The same command in both steps, or Cargo picks other features and compiles everything again.
    buildPhase = ''
      runHook preBuild
      cargo build --release --frozen --workspace -j $NIX_BUILD_CORES
      runHook postBuild
    '';
    # The tests run in the dev shell: `cargo test`.
    doCheck = false;
  };

  dependencies = rustPlatform.buildRustPackage (common // {
    pname = "${name}-dependencies";
    src = source (map (c: "${c}/Cargo.toml") crates);
    postPatch = ''
      for f in ${toString roots}; do mkdir -p "$(dirname "$f")"; echo 'fn main() {}' > "$f"; done
    '';
    # Since 1.100 Cargo keeps everything it makes for a package in build/<package>.
    installPhase = ''
      cd target/release/build
      rm -r ${toString own}
      tar -c . | zstd -T$NIX_BUILD_CORES > $out
    '';
    dontFixup = true;
  });
in
rustPlatform.buildRustPackage (common // {
  pname = name;
  src = source [ "crates" ];
  preBuild = ''
    mkdir -p target/release/build
    tar -xf ${dependencies} -C target/release/build
  '';
  installPhase = ''
    runHook preInstall
    for p in ${toString programs}; do install -Dm755 -t $out/bin target/release/$p; done
    runHook postInstall
  '';
  # Libraries opened at run time are found through the program itself. A wrapper that sets LD_LIBRARY_PATH would hand it on
  # to every app the launcher starts.
  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/${name}-ui
  '';
  passthru = { inherit dependencies; };
  meta = {
    description = "Keyboard-first launcher for Wayland: apps, commands and a lasting log";
    license = lib.licenses.gpl3Plus;
    platforms = [ "x86_64-linux" ];
    mainProgram = name;
  };
})
