# `nix flake check`: the module in small systems. A script stands in for the launcher, so this never compiles it.
{ self, name, pkgs, otherNixpkgs }:
let
  lib = pkgs.lib;
  standIn = pkgs.writeShellScriptBin name "exec sleep infinity";
  configuration = nixpkgs: system: settings: nixpkgs.lib.nixosSystem {
    modules = [
      self.nixosModules.default
      {
        nixpkgs.hostPlatform = system;
        boot.isContainer = true; # no kernel and no boot loader to download
        system.stateVersion = "26.11";
        programs.${name} = { enable = true; } // settings;
      }
    ];
  };
  installs = path: machine: lib.any (p: "${p}" == "${path}") machine.config.environment.systemPackages;
  own = self.packages.x86_64-linux.${name};
  failed = machine: map (a: a.message) (lib.filter (a: !a.assertion) machine.config.assertions);

  # What must hold without building anything.
  rules = {
    "a system with another nixpkgs gets the package from the cache" = installs own (configuration otherNixpkgs "x86_64-linux" { });
    "autostart = false installs it without a service" =
      let machine = configuration self.inputs.nixpkgs "x86_64-linux" { autostart = false; };
      in installs own machine && !(machine.config.systemd.user.services ? ${name});
    "another processor gets one clear message" =
      let messages = failed (configuration self.inputs.nixpkgs "aarch64-linux" { });
      in lib.length messages == 1 && lib.hasInfix "no package for aarch64-linux" (lib.head messages);
  };
  broken = lib.attrNames (lib.filterAttrs (_: ok: !ok) rules);
  machine = configuration self.inputs.nixpkgs "x86_64-linux" { package = standIn; };
in
{
  module = assert lib.assertMsg (broken == [ ]) "not true any more: ${lib.concatStringsSep "; " broken}";
    pkgs.runCommand "${name}-module" { nativeBuildInputs = [ pkgs.systemd ]; } ''
      system=${machine.config.system.build.toplevel}
      unit=$system/etc/systemd/user/${name}.service
      test -x $system/sw/bin/${name}
      test -e $system/etc/systemd/user/graphical-session.target.wants/${name}.service
      # Its own PATH would hide the user's programs from it and from every app it starts.
      ! grep PATH= $unit
      SYSTEMD_UNIT_PATH=$system/etc/systemd/user: XDG_RUNTIME_DIR=$TMPDIR HOME=$TMPDIR systemd-analyze --user verify --man=no $unit
      cp $unit $out
    '';
}
