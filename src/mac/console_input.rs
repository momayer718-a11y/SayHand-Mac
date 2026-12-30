use super::*;
pub struct Terminal;
pub fn start(on: impl Fn(Typed) + Send + 'static) -> Option<Terminal> {
    std::thread::Builder::new()
        .name("terminal".into())
        .spawn(move || {
            let mut editor = Editor::default();
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                for t in editor.feed(&(line + "\n")) {
                    on(t)
                }
            }
        })
        .ok()?;
    Some(Terminal)
}
