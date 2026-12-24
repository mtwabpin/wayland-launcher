# A copy of the workspace that needs nothing but GPUI: our crates without code, and only those of their dependencies that belong to GPUI's
# own. They stay in, because the features we ask of them decide how GPUI is compiled.
{ lib, runCommand, writeText, workspace, root, programs }:
let
  crates = lib.listToAttrs (map
    (dir: let manifest = lib.importTOML (root + "/crates/${dir}/Cargo.toml"); in lib.nameValuePair manifest.package.name { inherit dir manifest; })
    (lib.filter (dir: builtins.pathExists (root + "/crates/${dir}/Cargo.toml")) (lib.attrNames (builtins.readDir (root + "/crates")))));
  needs = names: lib.concatMap (n: lib.attrNames (crates.${n}.manifest.dependencies or { })) names;
  reach = names:
    let more = lib.unique (names ++ lib.filter (n: crates ? ${n}) (needs names));
    in if lib.length more == lib.length names then lib.sort lib.lessThan names else reach more;
  own = reach programs;

  # The packages in Cargo.lock. An entry there names another as "name", "name version" or "name version (source)".
  locked = (lib.importTOML (root + "/Cargo.lock")).package;
  byName = lib.groupBy (p: p.name) locked;
  find = entry:
    let words = lib.splitString " " entry; found = byName.${lib.head words}; in
    if lib.length words == 1 then lib.head found else lib.findFirst (p: p.version == lib.elemAt words 1) (throw "Cargo.lock has no ${entry}") found;
  key = p: { key = "${p.name} ${p.version}"; inherit p; };
  gpui = map (x: x.p) (lib.genericClosure {
    startSet = map key byName.gpui-kit;
    operator = x: map (e: key (find e)) (x.p.dependencies or [ ]);
  });
  isGpui = lib.genAttrs (map (p: p.name) gpui) (_: true);
  keep = lib.filterAttrs (n: _: isGpui ? ${n} || lib.elem n own);

  # Just enough TOML. Tables are written inline.
  toml = v:
    if lib.isAttrs v then "{ ${lib.concatStringsSep ", " (lib.mapAttrsToList (n: x: "${builtins.toJSON n} = ${toml x}") v)} }"
    else if lib.isList v then "[${lib.concatMapStringsSep ", " toml v}]"
    else builtins.toJSON v;
  file = values: lib.concatStrings (lib.mapAttrsToList (n: v: "${builtins.toJSON n} = ${toml v}\n") values);

  manifest = name:
    let m = crates.${name}.manifest; in file ({
      package = { inherit name; version = "0.0.0"; edition.workspace = true; rust-version.workspace = true; };
      dependencies = keep (m.dependencies or { });
    } // lib.optionalAttrs (m ? bin) { inherit (m) bin; });
  files = {
    "Cargo.toml" = file {
      workspace = workspace.workspace // {
        members = map (n: "crates/${crates.${n}.dir}") own;
        package = removeAttrs workspace.workspace.package [ "version" ];
        dependencies = keep workspace.workspace.dependencies;
      };
      profile.release = workspace.profile.release;
    };
    "Cargo.lock" = lock;
  } // lib.listToAttrs (lib.concatMap (n: [
    (lib.nameValuePair "crates/${crates.${n}.dir}/Cargo.toml" (manifest n))
    (lib.nameValuePair "crates/${crates.${n}.dir}/src/${if crates.${n}.manifest ? bin then "main.rs" else "lib.rs"}" "fn main() {}\n")
  ]) own);

  entry = p: "\n[[package]]\n" + file p;
  lock = "version = 4\n" + lib.concatMapStrings entry (lib.sort (a: b: a.name < b.name || a.name == b.name && a.version < b.version) (
    gpui ++ map (name: { inherit name; version = "0.0.0"; } // {
      dependencies = lib.filter (e: let n = lib.head (lib.splitString " " e); in isGpui ? ${n} || lib.elem n own) ((lib.head byName.${name}).dependencies or [ ]);
    }) own
  ));
in
{
  inherit own lock;
  source = runCommand "source" { } (lib.concatStrings (lib.mapAttrsToList (path: text: "install -Dm644 ${writeText (baseNameOf path) text} $out/${path}\n") files));
}
