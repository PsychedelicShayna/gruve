//! Private differential test fixture. Only use disposable credentials on stdin.
use std::io::{self, BufRead, Write};
use voiceportald::{
    Token,
    phones::{Permit, Registry, Scope},
};

fn field(hex: &str) -> Option<[u8; 32]> {
    if hex.is_empty() || hex.len() > 64 || !hex.len().is_multiple_of(2) || !hex.is_ascii() {
        return None;
    }
    let mut field = [0; 32];
    for (i, b) in field.iter_mut().take(hex.len() / 2).enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(field)
}

fn query(registry: &Registry, permits: &mut Vec<Permit>, line: &str) -> Option<String> {
    let yes = |ok| String::from(if ok { "yes" } else { "no" });
    let handle = |s: &str| permits.get(s.parse::<usize>().ok()?);
    let parts: Vec<_> = line.split_ascii_whitespace().collect();
    Some(match parts.as_slice() {
        ["auth", kind, presented, shared] => {
            let scope = match *kind {
                "audio" => Scope::Audio,
                "input" => Scope::Input,
                _ => return None,
            };
            let shared = Token::new(&field(shared)?)?;
            let Some(permit) = registry.authorize(scope, &field(presented)?, &shared) else {
                return Some("denied".into());
            };
            let result = format!(
                "ok {} {}",
                permits.len(),
                permit.phone_id().unwrap_or("shared")
            );
            permits.push(permit);
            result
        }
        ["reload"] => String::from(if registry.reload().is_ok() {
            "ok"
        } else {
            "error"
        }),
        ["valid", id] => yes(handle(id)?.is_valid()),
        ["same", a, b] => yes(handle(a)?.same_generation(handle(b)?)),
        _ => return None,
    })
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let Some(path) = args.next() else {
        println!("error");
        return Ok(());
    };
    let registry = if path == "-" {
        Registry::legacy()
    } else {
        let Ok(registry) = Registry::open(&path) else {
            println!("error");
            return Ok(());
        };
        registry
    };
    let _watch = if path != "-" && args.next().is_none() {
        Some(registry.watch()?)
    } else {
        None
    };
    let mut permits = Vec::new();
    let mut out = io::stdout().lock();
    writeln!(out, "ready")?;
    out.flush()?;
    for line in io::stdin().lock().lines() {
        let reply = query(&registry, &mut permits, &line?).unwrap_or_else(|| "error".into());
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}
