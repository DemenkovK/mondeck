//! Writes the icon to a `.ico` file, to look at it:
//! `cargo run -p mondeck-icon --example ico -- mondeck.ico`

fn main() -> std::io::Result<()> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "mondeck.ico".to_owned());
    std::fs::write(
        &path,
        mondeck_icon::ico(&[16, 20, 24, 32, 48, 64, 128, 256]),
    )?;
    println!("wrote {path}");
    Ok(())
}
