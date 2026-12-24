{
  description = "Wayland launcher: milestone 0 prototypes";

  # Same nixpkgs revision as the owner's NixOS 26.11 system, so Mesa and Wayland match the running session.
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/278fc0985ac9e8660f513971a9192699f0b63dd1";
  # Only for its Rust 1.100, which GPUI 0.3 needs. Goes away once the revision above has it.
  inputs.nixpkgs-rust.url = "github:NixOS/nixpkgs/a9e9ea4fb7bfe099fbe8afef255d5b60ac9e2b59";

  outputs = { self, nixpkgs, nixpkgs-rust }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs { inherit system; };
      lib = pkgs.lib;
      newerRust = { inherit (import nixpkgs-rust { inherit system; }) cargo rustc clippy rustfmt; };

      # Libraries that Rust crates open at run time with dlopen, so they never show up as linked.
      runtimeLibs = with pkgs; [ wayland libxkbcommon libglvnd vulkan-loader libgbm fontconfig freetype ];

      # Each prototype owns its folder: Cargo.toml, Cargo.lock and package.nix. Nothing is shared between them.
      spike = name: pkgs.callPackage (./spikes + "/${name}/package.nix")
        ({ inherit runtimeLibs; } // lib.optionalAttrs (name == "ui") { inherit newerRust; });
      names = lib.filter (n: builtins.pathExists (./spikes + "/${n}/package.nix")) [ "ui" "worker" "wallpaper" ];
      spikes = lib.genAttrs names spike;
    in
    {
      packages.${system} = spikes // {
        default = pkgs.symlinkJoin { name = "launcher-milestone-0"; paths = lib.attrValues spikes; };
      };

      devShells.${system}.default = pkgs.mkShell {
        nativeBuildInputs = lib.attrValues newerRust ++ (with pkgs; [
          pkg-config cmake mold
          # Test tools
          jq grim wtype wlrctl wlr-randr wayland-utils cage sway imagemagick swaybg foot python3 strace gitleaks
        ]);
        buildInputs = runtimeLibs ++ (with pkgs; [ wayland-protocols wayland-scanner libxcb libx11 ]);
        LD_LIBRARY_PATH = lib.makeLibraryPath runtimeLibs;
        # Shared machine: cap every build.
        CARGO_BUILD_JOBS = "4";
        # A fast linker, for the dev shell only.
        CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-C link-arg=-fuse-ld=mold";
      };
    };
}
