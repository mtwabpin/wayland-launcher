# A Cargo package without code that needs what our crates need, as far as it belongs to GPUI: GPUI, and the crates that GPUI uses too, because
# the features we ask of those decide how GPUI is compiled. It changes when one of these does, and not with the rest of our code.
{ lib, runCommand, writeText, workspace, root, programs }:
let
  crates = lib.listToAttrs (map
    (dir: let manifest = lib.importTOML (root + "/crates/${dir}/Cargo.toml"); in lib.nameValuePair manifest.package.name manifest)
    (lib.filter (dir: builtins.pathExists (root + "/crates/${dir}/Cargo.toml")) (lib.attrNames (builtins.readDir (root + "/crates")))));
  # Our crates in the programs, and what these ask for: "1", { version, features } or { workspace, features }.
  own = map (x: x.key) (lib.genericClosure {
    startSet = map (key: { inherit key; }) programs;
    operator = x: map (key: { inherit key; }) (lib.filter (n: crates ? ${n}) (lib.attrNames (crates.${x.key}.dependencies or { })));
  });
  table = d: if lib.isString d then { version = d; } else d;
  asked = lib.concatMap (c: lib.mapAttrsToList (n: d:
    let own' = table d; shared = lib.optionalAttrs (own'.workspace or false) (table workspace.workspace.dependencies.${n}); in {
      package = own'.package or shared.package or n;
      version = own'.version or shared.version;
      default-features = own'.default-features or shared.default-features or true;
      features = own'.features or [ ] ++ shared.features or [ ];
    }) (lib.filterAttrs (n: _: !(crates ? ${n})) (crates.${c}.dependencies or { }))) own;

  # Cargo.lock names what a package needs as "name", "name version" or "name version (source)".
  byName = lib.groupBy (p: p.name) (lib.importTOML (root + "/Cargo.lock")).package;
  find = need: let words = lib.splitString " " need; in
    lib.findFirst (p: lib.length words == 1 || p.version == lib.elemAt words 1) (throw "Cargo.lock has no ${need}") byName.${lib.head words};
  gpui = map (x: x.p) (lib.genericClosure {
    startSet = map (p: { key = "${p.name} ${p.version}"; inherit p; }) byName.gpui-kit;
    operator = x: map (need: let p = find need; in { key = "${p.name} ${p.version}"; inherit p; }) (x.p.dependencies or [ ]);
  });
  isGpui = lib.genAttrs (map (p: p.name) gpui) (_: true);
  dependencies = lib.mapAttrs (_: ds: {
    inherit (lib.head ds) package version;
    default-features = lib.any (d: d.default-features) ds;
    features = lib.naturalSort (lib.unique (lib.concatMap (d: d.features) ds));
  }) (lib.groupBy (d: "${d.package}-${lib.stringAsChars (c: if builtins.match "[0-9a-z]" c == null then "_" else c) d.version}")
    (lib.filter (d: isGpui ? ${d.package}) asked));

  # Just enough TOML. Tables inside a table are written inline.
  toml = v:
    if lib.isAttrs v then "{ ${lib.concatStringsSep ", " (lib.mapAttrsToList (n: x: "${n} = ${toml x}") v)} }"
    else if lib.isList v then "[${lib.concatMapStringsSep ", " toml v}]"
    else builtins.toJSON v;
  section = title: values: "\n[${title}]\n" + lib.concatStrings (lib.mapAttrsToList (n: v: "${n} = ${toml v}\n") values);
in
rec {
  # Cargo adds our own package to this list itself.
  lock = "version = 4\n" + lib.concatMapStrings (section "[package]") (lib.sort (a: b: "${a.name} ${a.version}" < "${b.name} ${b.version}") gpui);
  manifest = section "package" { name = "gpui-step"; version = "0.0.0"; inherit (workspace.workspace.package) edition rust-version; }
    + section "workspace" { inherit (workspace.workspace) resolver; }
    + section "dependencies" dependencies
    + section "profile.release" workspace.profile.release;
  source = runCommand "source" { } ''
    install -D ${writeText "Cargo.toml" manifest} $out/Cargo.toml
    install -D ${writeText "Cargo.lock" lock} $out/Cargo.lock
    install -D ${writeText "main.rs" "fn main() {}"} $out/src/main.rs
  '';
}
