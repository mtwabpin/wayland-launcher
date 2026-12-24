# programs.launcher for NixOS and for Home Manager: the same options and the same service.
{ self, name, home ? false }:
{ config, lib, pkgs, ... }:
let
  cfg = config.programs.${name};
  system = pkgs.stdenv.hostPlatform.system;
  packages = lib.optional (cfg.package != null) cfg.package;
  toml = pkgs.formats.toml { };
  file = toml.generate "${name}.toml" cfg.settings;
  files = lib.optionalAttrs (cfg.settings != { }) { "${name}/config.toml".source = file; };

  Unit = {
    Description = "Launcher, waiting for its key";
    PartOf = "graphical-session.target";
    After = "graphical-session.target";
    # Without a Wayland session there is nothing to show it on.
    ConditionEnvironment = "WAYLAND_DISPLAY";
    # Restart a crashed launcher, but give up after 5 crashes in a minute.
    StartLimitIntervalSec = 60;
    StartLimitBurst = 5;
  };
  Service = {
    ExecStart = "${lib.getExe' cfg.package name} start";
    # After new settings: a restart would close an open window.
    ExecReload = "${lib.getExe' cfg.package name} reload";
    Restart = "on-failure";
    RestartSec = 1;
    # Stop only the launcher itself. An app it started that still counts as part of the service keeps running, with the work in it.
    KillMode = "process";
  };
  wantedBy = [ "graphical-session.target" ];
in
{
  options.programs.${name} = {
    enable = lib.mkEnableOption "the launcher";
    package = lib.mkOption {
      type = lib.types.nullOr lib.types.package;
      # Built with the nixpkgs of this flake and not with yours: only that one is in the cache.
      default = self.packages.${system}.${name} or null;
      defaultText = lib.literalMD "the package of the launcher's own flake";
      description = "The launcher to install.";
    };
    settings = lib.mkOption {
      inherit (toml) type;
      default = { };
      example = { results = 6; aliases.gs = "$ git status"; };
      description = "The launcher's `config.toml`${lib.optionalString (!home) ", for all users. What a user has in `~/.config/${name}/config.toml` counts more"}.";
    };
    autostart = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Start the launcher with the graphical session, so that its window opens at once. When off, the first `${name} toggle` starts it.";
    };
  };

  config = lib.mkIf cfg.enable (lib.mkMerge [
    {
      assertions = [{
        assertion = cfg.package != null;
        message = "programs.${name}: there is no package for ${system}, only for ${lib.concatStringsSep ", " (lib.attrNames self.packages)}. Turn it off on this computer, or set programs.${name}.package.";
      }];
    }
    (if home then { home = { inherit packages; }; xdg.configFile = files; } else { environment = { systemPackages = packages; etc = lib.mapAttrs' (path: lib.nameValuePair "xdg/${path}") files; }; })
    (lib.mkIf (cfg.autostart && cfg.package != null) {
      systemd.user.services.${name} =
        if home then { inherit Unit Service; Install.WantedBy = wantedBy; }
        else {
          unitConfig = Unit;
          serviceConfig = Service;
          inherit wantedBy;
          # NixOS gives a service a short PATH of its own. The launcher, and every app it starts, needs the one of the session.
          enableDefaultPath = false;
          reloadTriggers = lib.optional (cfg.settings != { }) file;
        };
    })
  ]);
}
