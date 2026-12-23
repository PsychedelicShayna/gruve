fn main() {
    if let Err(err) = eva_ears::run() {
        eprintln!("eva-ears: command failed");
        eprintln!();
        eprintln!("what failed:");
        eprintln!("  {err:#}");
        eprintln!();
        eprintln!("what you can try:");
        eprintln!("  eva-ears --help");
        eprintln!("  eva-ears config");
        eprintln!("  eva-ears completions fish > ~/.config/fish/completions/eva-ears.fish");
        eprintln!("  journalctl --user -u eva-ears.service -e");
        std::process::exit(1);
    }
}
