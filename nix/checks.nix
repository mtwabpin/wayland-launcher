# `nix flake check`: the module in small systems. A script stands in for the launcher, except in the last check.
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
  machine = configuration self.inputs.nixpkgs "x86_64-linux" { package = standIn; settings = { results = 6; aliases.gs = "$ git status"; }; };
  plugin = pkgs.linkFarm "planted-plugin" {
    "plugin.toml" = (pkgs.formats.toml { }).generate "plugin.toml" {
      id = "planted"; name = "Planted"; version = "1.0.0"; api = 1; main = "main.lua"; about = "For the test";
      events = [ "start" "opened" ];
      command = [ { name = "hello"; about = "Says hello"; } ];
    };
    "main.lua" = pkgs.writeText "main.lua" ''
      on("start", function() end)
      on("opened", function() end)
      command("hello", function(args)
        store.set("times", (store.get("times") or 0) + 1)
        log("hello " .. args[1] .. ", " .. store.get("times") .. " time, " .. (io and "with" or "without") .. " files")
      end)
    '';
  };
in
{
  module = assert lib.assertMsg (broken == [ ]) "not true any more: ${lib.concatStringsSep "; " broken}";
    pkgs.runCommand "${name}-module" { nativeBuildInputs = [ pkgs.systemd ]; } ''
      system=${machine.config.system.build.toplevel}
      unit=$system/etc/systemd/user/${name}.service
      test -x $system/sw/bin/${name}
      test -e $system/etc/systemd/user/graphical-session.target.wants/${name}.service
      grep -qx "results = 6" $system/etc/xdg/${name}/config.toml
      grep -q ^X-Reload-Triggers= $unit
      # Its own PATH would hide the user's programs from it and from every app it starts.
      ! grep PATH= $unit
      SYSTEMD_UNIT_PATH=$system/etc/systemd/user: XDG_RUNTIME_DIR=$TMPDIR HOME=$TMPDIR systemd-analyze --user verify --man=no $unit
      cp $unit $out
    '';

  # The service in a virtual machine, about a minute: it sees the session's environment, reads new settings, comes back after a crash but not forever, and
  # the apps it started outlive it.
  service = pkgs.testers.runNixOSTest {
    name = "${name}-service";
    nodes.machine = {
      imports = [ self.nixosModules.default ];
      virtualisation.cores = 1;
      users.users.somebody = { isNormalUser = true; uid = 1000; linger = true; };
      # What a compositor brings: a target that pulls in graphical-session.target.
      systemd.user.targets.compositor.unitConfig = { BindsTo = "graphical-session.target"; Wants = "graphical-session.target"; };
      specialisation.settings.configuration.programs.${name}.settings.results = lib.mkForce 7;
      programs.${name} = {
        enable = true;
        # Notes what it was given, and starts an app that stays in the service's cgroup.
        settings.results = 6;
        package = pkgs.writeShellScriptBin name ''
          echo "$1 $WAYLAND_DISPLAY PATH=$PATH DATA=$XDG_DATA_DIRS" >> /tmp/started
          [ "$1" = start ] || exit 0
          ${pkgs.util-linux}/bin/setsid ${pkgs.coreutils}/bin/sleep 1000 &
          ${pkgs.coreutils}/bin/sleep infinity & wait
        '';
      };
    };
    testScript = ''
      def user(command): return machine.succeed(f"su - somebody -c 'export XDG_RUNTIME_DIR=/run/user/1000; {command}'").strip()
      def starts(): return machine.succeed("cat /tmp/started").strip().splitlines()
      def apps(): return int(machine.succeed("pgrep -cf '[s]leep 1000'"))
      def crash(): machine.succeed("kill -SEGV " + user("systemctl --user show -P MainPID ${name}"))

      machine.wait_for_unit("user@1000.service")
      user("WAYLAND_DISPLAY=wayland-7 XDG_DATA_DIRS=/session/data PATH=/session/bin:$PATH systemctl --user import-environment WAYLAND_DISPLAY XDG_DATA_DIRS PATH")
      user("systemctl --user start compositor.target")
      machine.wait_until_succeeds("test -e /tmp/started")
      assert starts()[0].startswith("start wayland-7 PATH=/session/bin:") and starts()[0].endswith("DATA=/session/data"), starts()

      # New settings: the same process reads them.
      before = user("systemctl --user show -P MainPID ${name}")
      machine.succeed("/run/current-system/specialisation/settings/bin/switch-to-configuration test")
      assert starts()[-1].startswith("reload wayland-7 "), starts()
      assert user("systemctl --user show -P MainPID ${name}") == before
      machine.succeed("rm /tmp/started")

      crash()
      machine.wait_until_succeeds("test $(wc -l < /tmp/started) = 1")
      assert apps() == 2
      user("systemctl --user stop ${name}")
      assert apps() == 2

      user("systemctl --user reset-failed ${name}; systemctl --user start ${name}")
      for n in range(3, 7):
          crash()
          machine.wait_until_succeeds(f"test $(wc -l < /tmp/started) = {n}")
      crash()
      machine.wait_until_succeeds("journalctl _UID=1000 | grep -q '${name}.service: Failed with result .start-limit-hit'")
    '';
  };

  # The finished package in a virtual machine with a compositor: it starts with the session, reads its settings, runs no plugin before the user
  # agreed, and an app it opens gets a systemd scope of its own, so that the app outlives it. This one compiles the launcher, if the cache
  # doesn't have it.
  real = pkgs.testers.runNixOSTest {
    name = "${name}-real";
    nodes.machine = {
      imports = [ self.nixosModules.default ];
      virtualisation = { cores = 2; memorySize = 2048; };
      hardware.graphics.enable = true;
      users.users.somebody = { isNormalUser = true; uid = 1000; linger = true; };
      environment.systemPackages = [
        pkgs.acct
        (pkgs.writeShellScriptBin "planted" "exec ${pkgs.coreutils}/bin/sleep 1000")
        (pkgs.makeDesktopItem { name = "org.example.Planted"; desktopName = "Planted"; exec = "planted"; })
      ];
      programs.${name} = { enable = true; settings = { plugins = false; aliases.pl = "open Planted"; }; };
      specialisation.plugins.configuration.programs.${name}.settings = lib.mkForce { aliases.pl = "open Planted"; }; # plugins as they are by default
      systemd.user.targets.compositor.unitConfig = { BindsTo = "graphical-session.target"; Wants = "graphical-session.target"; };
      systemd.user.services.sway = {
        path = [ pkgs.bash ];
        environment = { WLR_BACKENDS = "headless"; WLR_RENDERER = "pixman"; WLR_LIBINPUT_NO_DEVICES = "1"; };
        serviceConfig.ExecStart = "${pkgs.sway}/bin/sway -c ${pkgs.writeText "sway" "exec systemctl --user import-environment WAYLAND_DISPLAY && systemctl --user start compositor.target\n"}";
      };
    };
    testScript = ''
      def user(command, do=machine.succeed): return do(f"su - somebody -c 'export XDG_RUNTIME_DIR=/run/user/1000; export WAYLAND_DISPLAY=wayland-1; {command}'").strip()
      def run(line, do=machine.succeed): return user(f"${name} run --wait \"{line}\" 2>&1", do)
      def ready(): user("until ${name} status; do sleep 0.2; done", lambda c: machine.succeed(c, timeout=120))
      def open_and_hide(): user("${name} toggle; sleep 2; ${name} hide")
      def workers(): return int(machine.succeed("lastcomm -f /tmp/processes ${name}-worker | wc -l"))

      machine.wait_for_unit("user@1000.service")
      # The kernel notes every process that ends. A plugin's worker lives too short to be seen.
      machine.succeed("touch /tmp/processes && accton /tmp/processes")
      user("mkdir -p ~/.local/share/${name}/plugins && cp -rL --no-preserve=mode ${plugin} ~/.local/share/${name}/plugins/planted")
      user("systemctl --user start sway")
      ready()

      with subtest("switched off, no plugin runs, neither one in the user's folder nor a bundled one"):
          for line in ["plugin", "plugin allow planted", "plugin add todo"]:
              assert "Plugins are off" in run(line, machine.fail)
          run("hello VM", machine.fail)
          open_and_hide()
          assert workers() == 0

      with subtest("by default the bundled ones are listed, and none runs before the user agreed"):
          machine.succeed("/run/current-system/specialisation/plugins/bin/switch-to-configuration test")
          user("systemctl --user restart ${name}")
          ready()
          plugins = run("plugin")
          for bundled in "${toString (lib.attrNames (builtins.readDir ../plugins))}".split():
              assert bundled in plugins, plugins
          open_and_hide()
          assert workers() == 0

      with subtest("a bundled one asks for its permission first, then runs, also after a restart"):
          assert "not allowed" in run("plugin add todo")
          run("todo buy milk", machine.fail)
          open_and_hide()
          assert workers() == 0
          run("plugin allow todo")
          assert run("todo buy milk") == "Added to your list: today"
          assert workers() > 0
          user("systemctl --user restart ${name}")
          ready()
          assert run("todo feed the cat tomorrow") == "Added to your list: tomorrow"

      with subtest("one from the user's folder does the same, without access to files"):
          run("plugin allow planted")
          said = run("hello VM")
          assert said == "hello VM, 1 time, without files", said
          assert workers() > 0

      with subtest("an app has a scope of its own and outlives the launcher"):
          run("pl") # through an alias from the settings
          machine.wait_until_succeeds("pgrep -f '[s]leep 1000'", timeout=30)
          app = machine.succeed("pgrep -f '[s]leep 1000'").strip()
          group = machine.succeed(f"cat /proc/{app}/cgroup").strip()
          assert "/app-${name}-org.example.Planted-" in group, group
          user("systemctl --user restart ${name}")
          user("systemctl --user stop ${name}")
          machine.succeed(f"kill -0 {app}")
    '';
  };
}
