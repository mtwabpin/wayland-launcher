//! What `plugin new` starts with.
pub fn files(id: &str, js: bool) -> [(&'static str, String); 2] {
    let mut name = id.replace('-', " ");
    name[..1].make_ascii_uppercase();
    let main = if js { "main.js" } else { "main.lua" };
    let toml = format!(
        r#"id = "{id}"
name = "{name}"
version = "0.1.0"
api = 1
main = "{main}"
about = "What it does, in a few words"

[[command]]
name = "{id}"
usage = "[<name>]"
about = "Says hello"

# Ask only for what you need. The user sees the reason and has to agree.
# [permissions.internet]
# hosts = ["api.example.org"]
# why = "Gets the forecast"
"#
    );
    let code = if js {
        format!(
            r#"command("{id}", args => {{
  const count = (store.get("count") ?? 0) + 1;
  store.set("count", count);
  out.text(["Hello ", {{ text: args[0] ?? "you", tone: "accent" }}, "!"]);
  log(`Run ${{count}}, at ${{time.format()}}`, "dim");
}});
"#
        )
    } else {
        format!(
            r#"command("{id}", function(args)
  local count = (store.get("count") or 0) + 1
  store.set("count", count)
  out.text {{ "Hello ", {{ text = args[1] or "you", tone = "accent" }}, "!" }}
  log("Run " .. count .. ", at " .. time.format(), "dim")
end)
"#
        )
    };
    [("plugin.toml", toml), (main, code)]
}
