// Add Mac-only entry points to the original first-run flow, without changing
// the DOM implementation used by the Windows build.
(() => {
  const label = (zh, en) => state.lang === "zh" ? zh : en;
  const entry = (id, zh, en) => el("button", {
    class: "mac-entry", id: "mac-" + id, onclick: () => tell(id),
  }, label(zh, en));
  const decorate = (name, extend) => {
    const base = PAGES[name];
    PAGES[name] = () => {
      const contents = base();
      extend(contents);
      return contents;
    };
  };
  const practice = () => el("div", { class: "mac-tools" },
    entry("practice", "离线演示 · 无需账号", "Try offline without an account"));
  const controls = () => el("div", { class: "mac-tools" },
    entry("permissions", "系统权限", "Permissions"), entry("controls", "控制与费用", "Controls & costs"));
  decorate("hello", items => items.splice(-1, 0, practice()));
  decorate("first", items => items.splice(-1, 0, practice()));
  decorate("ready", items => items.splice(-1, 0, controls()));
  decorate("key", items => {
    const info = view.who === "api"
      ? label("OpenAI API 与 ChatGPT 订阅分开计费。连接后仍需确认账号有权使用所选模型。",
              "API use is billed separately from ChatGPT. Model access depends on your API project.")
      : label("使用 DeepSeek 开放平台的密钥，按服务商用量计费。", "Use a key from the DeepSeek platform. Usage is metered.");
    items.splice(-2, 0, el("p", { class: "mac-detail" }, info), controls());
  });
})();
