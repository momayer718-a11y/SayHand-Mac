pub const MOST: usize = 254;
pub fn programs() -> anyhow::Result<Vec<String>> {
    let mut names: Vec<String> = serde_json::from_value(crate::mac::query("apps"))?;
    names.truncate(MOST);
    Ok(names)
}
