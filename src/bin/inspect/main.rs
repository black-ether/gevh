use gevh::session::import;
use std::path::Path;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if !(2..=3).contains(&args.len()) || !matches!(args[0].as_str(), "gev" | "codex") {
        return Err("usage: inspect gev|codex FILE [ROUND_NUMBER]".into());
    }
    let s = import(&args[0], Path::new(&args[1]))?;
    let view = s
        .projection(args.get(2).map(|x| x.parse()).transpose()?)
        .ok_or("round not found")?;
    println!("{}", serde_json::to_string_pretty(&view)?);
    Ok(())
}
