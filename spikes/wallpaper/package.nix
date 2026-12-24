# Called from the repo's flake. EGL and Wayland are linked, not opened at run time, so the linker already records
# where they are and no wrapper is needed. The GPU driver itself comes from /run/opengl-driver, through libglvnd.
{ lib, rustPlatform, pkg-config, libglvnd, wayland, runtimeLibs ? [ ] }:

rustPlatform.buildRustPackage {
  pname = "shader-wallpaper";
  version = "0.0.0";
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./src ./shaders ];
  };
  cargoLock.lockFile = ./Cargo.lock;
  nativeBuildInputs = [ pkg-config ];
  buildInputs = [ libglvnd wayland ];
  postInstall = "install -Dm644 shaders/LICENSE $out/share/licenses/shader-wallpaper/shaders-LICENSE";
  meta = {
    description = "GLSL ES 3.00 wallpapers on every monitor, and image export (milestone 0 prototype)";
    # Ours, and the shaders converted from Kolahal's, which keep their own licence.
    license = with lib.licenses; [ gpl3Plus mit ];
    mainProgram = "shader-wallpaper";
  };
}
