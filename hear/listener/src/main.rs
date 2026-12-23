fn main() {
    if let Err(err) = gruve_listen::run() {
        eprintln!("gruve-listen: command failed");
        eprintln!();
        eprintln!("what failed:");
        eprintln!("  {err:#}");
        eprintln!();
        eprintln!("what you can try:");
        eprintln!("  gruve-listen --help");
        eprintln!("  gruve-listen config");
        eprintln!("  gruve-listen completions fish > ~/.config/fish/completions/gruve-listen.fish");
        eprintln!("  journalctl --user -u gruve-listen.service -e");
        std::process::exit(1);
    }
}
