//! `katydid list`: everything the value parsers accept, read from the same
//! tables they use, so the listing cannot drift from what is accepted.

use katydid_core::{Cipher, Compression, Format, KdfCost, Mode};

pub fn run() {
    println!("formats:");
    for format in Format::ALL {
        let modes: Vec<&str> = Mode::ALL
            .into_iter()
            .filter(|&m| katydid_core::check_supported(format, m).is_ok())
            .map(Mode::id)
            .collect();
        println!("  {:<22}modes: {}", format.id(), modes.join(", "));
        if let Some(why) = format.codec().missing() {
            println!("  {:<22}{why}", "");
        }
    }
    println!("modes:");
    for mode in Mode::ALL {
        println!("  {:<22}{}", mode.id(), mode.label());
    }
    println!("ciphers (all keyed by Argon2id):");
    for cipher in Cipher::ALL {
        println!("  {:<22}{}", cipher.id(), cipher.label());
    }
    println!("compression (--compress):");
    for compression in Compression::ALL {
        println!("  {:<22}{}", compression.id(), compression.label());
    }
    println!("argon2id cost presets (--kdf):");
    for (name, cost) in KdfCost::PRESETS {
        println!(
            "  {:<22}{} MiB, {} passes",
            name,
            cost.memory_kib / 1024,
            cost.time
        );
    }
}
