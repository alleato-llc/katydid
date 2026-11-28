//! The `katydid` binary, driven the way a person or a script drives it.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

/// A scratch directory holding `cover.png`.
fn workdir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut img = RgbaImage::new(320, 240);
    let mut s = 7u32;
    for (x, y, p) in img.enumerate_pixels_mut() {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        let n = (s >> 28) as u8;
        *p = Rgba([(x / 2) as u8 + n, (y / 2) as u8 + n, 90 + n, 255]);
    }
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(dir.path().join("cover.png"), bytes).unwrap();
    dir
}

/// Run `katydid` in `dir` with no terminal, no inherited password, and
/// optional stdin.
fn run_with(dir: &Path, args: &[&str], stdin: Option<&[u8]>, env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_katydid"));
    cmd.current_dir(dir)
        .args(args)
        .env_remove("KATYDID_PASSWORD")
        .envs(env.iter().copied())
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(input) = stdin {
        child.stdin.take().unwrap().write_all(input).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn run(dir: &Path, args: &[&str]) -> Output {
    run_with(dir, args, None, &[])
}

fn ok(out: &Output) -> &Output {
    assert!(
        out.status.success(),
        "expected success\nstdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    );
    out
}

fn fails(out: &Output, needle: &str) {
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    let err = text(&out.stderr);
    assert!(err.starts_with("katydid: "), "{err}");
    assert!(err.contains(needle), "expected {needle:?} in: {err}");
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn hide_then_reveal_text_with_defaults() {
    let dir = workdir();
    let out = run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-t",
            "meet at noon",
            "-p",
            "pw",
            "--kdf",
            "light",
        ],
    );
    ok(&out);
    assert!(out.stdout.is_empty(), "status belongs on stderr");
    assert!(
        text(&out.stderr).contains("cover.webp (lsb, aes-256-gcm)"),
        "{}",
        text(&out.stderr)
    );
    assert!(dir.path().join("cover.webp").exists());

    let out = run(dir.path(), &["reveal", "cover.webp", "-p", "pw"]);
    ok(&out);
    // Piped stdout gets the note's exact bytes: no added newline.
    assert_eq!(out.stdout, b"meet at noon");
    assert!(text(&out.stderr).contains("found in lsb mode, aes-256-gcm"));
}

#[test]
fn every_format_mode_and_cipher_from_the_command_line() {
    let dir = workdir();
    let cases = [
        ("a.webp", "lsb", "none"),
        ("b.webp", "robust", "xchacha20-poly1305"),
        ("c.webp", "meta", "threefish-512"),
        ("d.avif", "robust", "chacha20-poly1305"),
        ("e.avif", "meta", "threefish-1024"),
        ("f.webp", "lossless", "aes"),
        ("g.avif", "lossy", "foxtrot"),
        ("h.webp", "container", "dorado"),
    ];
    for (out_name, mode, cipher) in cases {
        let note = format!("note for {out_name}");
        ok(&run(
            dir.path(),
            &[
                "hide",
                "cover.png",
                "-o",
                out_name,
                "-m",
                mode,
                "-c",
                cipher,
                "-t",
                &note,
                "-p",
                "pw",
                "--kdf",
                "light",
            ],
        ));
        let out = run(dir.path(), &["reveal", out_name, "-p", "pw"]);
        ok(&out);
        assert_eq!(text(&out.stdout), note, "{out_name} {mode} {cipher}");
    }
}

#[test]
fn avif_defaults_to_the_robust_mode() {
    let dir = workdir();
    let out = run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "--format",
            "avif",
            "-t",
            "x",
            "-p",
            "pw",
            "--kdf",
            "light",
            "--json",
        ],
    );
    ok(&out);
    let json = text(&out.stdout);
    assert!(json.contains(r#""output":"cover.avif""#), "{json}");
    assert!(
        json.contains(r#""format":"avif""#) && json.contains(r#""mode":"robust""#),
        "{json}"
    );
    assert!(
        json.contains(r#""quality":90"#) && json.contains(r#""strength":1"#),
        "{json}"
    );
}

#[test]
fn a_file_note_is_saved_under_its_own_name() {
    let dir = workdir();
    let payload: Vec<u8> = (0..3000u32).map(|i| (i * 13 % 256) as u8).collect();
    std::fs::write(dir.path().join("plans.bin"), &payload).unwrap();
    ok(&run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-f",
            "plans.bin",
            "-p",
            "pw",
            "--kdf",
            "light",
        ],
    ));
    std::fs::remove_file(dir.path().join("plans.bin")).unwrap();

    let out = run(dir.path(), &["reveal", "cover.webp", "-p", "pw"]);
    ok(&out);
    assert!(out.stdout.is_empty());
    assert!(
        text(&out.stderr).contains("saved 3000 bytes to ./plans.bin"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(
        std::fs::read(dir.path().join("plans.bin")).unwrap(),
        payload
    );

    // Again: refuses to clobber, then obeys --force, -o and "-o -".
    fails(
        &run(dir.path(), &["reveal", "cover.webp", "-p", "pw"]),
        "already exists",
    );
    ok(&run(
        dir.path(),
        &["reveal", "cover.webp", "-p", "pw", "--force"],
    ));
    ok(&run(
        dir.path(),
        &["reveal", "cover.webp", "-p", "pw", "-o", "elsewhere.bin"],
    ));
    assert_eq!(
        std::fs::read(dir.path().join("elsewhere.bin")).unwrap(),
        payload
    );
    let out = run(dir.path(), &["reveal", "cover.webp", "-p", "pw", "-o", "-"]);
    assert_eq!(ok(&out).stdout, payload);
}

#[test]
fn the_note_can_come_from_stdin() {
    let dir = workdir();
    ok(&run_with(
        dir.path(),
        &["hide", "cover.png", "-c", "none"],
        Some(b"piped in\nsecond line\n"),
        &[],
    ));
    let out = run(dir.path(), &["reveal", "cover.webp"]);
    assert_eq!(text(&ok(&out).stdout), "piped in\nsecond line\n");
}

#[test]
fn passwords_come_from_the_environment_or_a_file() {
    let dir = workdir();
    ok(&run_with(
        dir.path(),
        &["hide", "cover.png", "-t", "env", "--kdf", "light"],
        None,
        &[("KATYDID_PASSWORD", "from-env")],
    ));
    let out = run_with(
        dir.path(),
        &["reveal", "cover.webp"],
        None,
        &[("KATYDID_PASSWORD", "from-env")],
    );
    assert_eq!(text(&ok(&out).stdout), "env");

    // The file's first line is the password; the newline is not part of it.
    std::fs::write(dir.path().join("pw.txt"), "from-env\nignored\n").unwrap();
    let out = run(
        dir.path(),
        &["reveal", "cover.webp", "--password-file", "pw.txt"],
    );
    assert_eq!(text(&ok(&out).stdout), "env");
    fails(
        &run(
            dir.path(),
            &["reveal", "cover.webp", "--password-file", "missing.txt"],
        ),
        "missing.txt",
    );
}

#[test]
fn the_password_never_appears_in_help_or_output() {
    let dir = workdir();
    let out = run_with(
        dir.path(),
        &["hide", "--help"],
        None,
        &[("KATYDID_PASSWORD", "sekrit-value")],
    );
    assert!(!text(&out.stdout).contains("sekrit-value"));
    let out = run_with(
        dir.path(),
        &["hide", "cover.png", "-t", "x", "--kdf", "light", "--json"],
        None,
        &[("KATYDID_PASSWORD", "sekrit-value")],
    );
    ok(&out);
    assert!(
        !text(&out.stdout).contains("sekrit-value") && !text(&out.stderr).contains("sekrit-value")
    );
}

#[test]
fn wrong_or_missing_passwords_find_nothing() {
    let dir = workdir();
    ok(&run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-t",
            "x",
            "-p",
            "right",
            "--kdf",
            "light",
        ],
    ));
    fails(
        &run(dir.path(), &["reveal", "cover.webp", "-p", "wrong"]),
        "no hidden note found",
    );
    fails(
        &run(dir.path(), &["reveal", "cover.webp"]),
        "no hidden note found",
    );
    fails(
        &run(dir.path(), &["reveal", "cover.webp", "--no-password"]),
        "no hidden note found",
    );
    fails(
        &run(dir.path(), &["reveal", "cover.png", "-p", "right"]),
        "no hidden note found",
    );
}

#[test]
fn an_encrypting_hide_without_a_password_is_refused_not_prompted() {
    // stdin is not a terminal here, so there is nobody to ask.
    let dir = workdir();
    fails(
        &run(dir.path(), &["hide", "cover.png", "-t", "x"]),
        "needs a password",
    );
    fails(
        &run(
            dir.path(),
            &["hide", "cover.png", "-t", "x", "--no-password"],
        ),
        "needs a password",
    );
    assert!(!dir.path().join("cover.webp").exists());
}

#[test]
fn outputs_are_not_overwritten_without_force() {
    let dir = workdir();
    let args = ["hide", "cover.png", "-t", "x", "-c", "none"];
    ok(&run(dir.path(), &args));
    fails(&run(dir.path(), &args), "cover.webp already exists");
    ok(&run(
        dir.path(),
        &["hide", "cover.png", "-t", "y", "-c", "none", "--force"],
    ));
    assert_eq!(
        text(&run(dir.path(), &["reveal", "cover.webp"]).stdout),
        "y"
    );

    // A WebP cover's default output is a new name, never the cover itself.
    ok(&run(
        dir.path(),
        &["hide", "cover.webp", "-t", "z", "-c", "none"],
    ));
    assert!(dir.path().join("cover-katydid.webp").exists());
    fails(
        &run(
            dir.path(),
            &[
                "hide",
                "cover.webp",
                "-o",
                "cover.webp",
                "-t",
                "z",
                "-c",
                "none",
                "--force",
            ],
        ),
        "overwrite the cover",
    );
}

#[test]
fn bad_combinations_are_explained() {
    let dir = workdir();
    let d = dir.path();
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-o",
                "x.avif",
                "-m",
                "lsb",
                "-t",
                "x",
                "-c",
                "none",
            ],
        ),
        "AVIF cannot be written losslessly",
    );
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-o",
                "x.webp",
                "--format",
                "avif",
                "-t",
                "x",
                "-c",
                "none",
            ],
        ),
        "disagrees",
    );
    fails(
        &run(
            d,
            &["hide", "cover.png", "-o", "x.png", "-t", "x", "-c", "none"],
        ),
        "must end in .webp or .avif",
    );
    fails(
        &run(
            d,
            &["hide", "cover.png", "-t", "x", "-c", "none", "--bits", "5"],
        ),
        "LSB bits",
    );
    fails(
        &run(
            d,
            &["hide", "cover.png", "-t", "x", "-c", "none", "-q", "0"],
        ),
        "quality",
    );
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-t",
                "x",
                "-c",
                "none",
                "-m",
                "robust",
                "--strength",
                "9",
            ],
        ),
        "strength",
    );
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-t",
                "x",
                "-p",
                "pw",
                "--kdf-memory",
                "2000",
            ],
        ),
        "argon2id cost out of range",
    );
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-t",
                "x",
                "-p",
                "pw",
                "--kdf-memory",
                "9999999",
            ],
        ),
        "too large",
    );
    fails(
        &run(d, &["hide", "nope.png", "-t", "x", "-c", "none"]),
        "nope.png",
    );
    fails(&run(d, &["inspect", "nope.png"]), "nope.png");
    std::fs::write(d.join("junk.webp"), b"not an image").unwrap();
    fails(&run(d, &["reveal", "junk.webp"]), "image error");

    // Argument errors are clap's: exit code 2 and a usage hint.
    for args in [
        &["hide", "cover.png", "-c", "rot13"][..],
        &["hide", "cover.png", "-m", "invisible"],
        &["hide", "cover.png", "-t", "a", "-f", "b"],
        &["hide"],
        &["frobnicate"],
    ] {
        let out = run(d, args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
}

#[test]
fn a_note_too_big_for_the_cover_reports_both_sizes() {
    let dir = workdir();
    // xorshift noise: must not compress, or it would fit after all.
    let mut s = 0x9E3779B9u32;
    let big: Vec<u8> = (0..200_000)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s >> 24) as u8
        })
        .collect();
    std::fs::write(dir.path().join("big.bin"), big).unwrap();
    let out = run(
        dir.path(),
        &["hide", "cover.png", "-f", "big.bin", "-c", "none"],
    );
    fails(&out, "note too large for this cover");
    assert!(
        text(&out.stderr).contains("cover holds 28800"),
        "{}",
        text(&out.stderr)
    );
    // ...and meta takes it.
    ok(&run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-f",
            "big.bin",
            "-c",
            "none",
            "-m",
            "meta",
        ],
    ));
}

#[test]
fn custom_argon2id_cost_needs_no_flag_to_read_back() {
    let dir = workdir();
    for cipher in ["aes", "foxtrot", "dorado"] {
        ok(&run(
            dir.path(),
            &[
                "hide",
                "cover.png",
                "-t",
                "tuned",
                "-p",
                "pw",
                "-c",
                cipher,
                "--kdf-memory",
                "12",
                "--kdf-time",
                "1",
                "--force",
            ],
        ));
        assert_eq!(
            text(&ok(&run(dir.path(), &["reveal", "cover.webp", "-p", "pw"])).stdout),
            "tuned",
            "{cipher}"
        );
    }
}

#[test]
fn escalation_is_reported() {
    let dir = workdir();
    let out = run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-o",
            "s.webp",
            "-m",
            "robust",
            "-q",
            "50",
            "-t",
            "x",
            "-c",
            "none",
        ],
    );
    ok(&out);
    let err = text(&out.stderr);
    assert!(
        err.contains("quality 50, strength 2") && err.contains("was raised"),
        "{err}"
    );
}

#[test]
fn reveal_json_carries_the_text_and_escapes_it() {
    let dir = workdir();
    ok(&run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-t",
            "say \"hi\"\n\ttab\\",
            "-c",
            "none",
        ],
    ));
    let out = run(dir.path(), &["reveal", "cover.webp", "--json"]);
    assert_eq!(
        text(&ok(&out).stdout).trim_end(),
        r#"{"mode":"lsb","cipher":"none","compression":"none","bytes":14,"kind":"text","text":"say \"hi\"\n\ttab\\"}"#
    );
}

#[test]
fn compression_is_chosen_reported_and_read_back() {
    let dir = workdir();
    let prose = "It was the best of times, it was the worst of times. ".repeat(40);
    std::fs::write(dir.path().join("prose.txt"), &prose).unwrap();

    let mut embedded = std::collections::BTreeMap::new();
    for choice in ["auto", "none", "deflate", "zstd", "brotli"] {
        let out = run(
            dir.path(),
            &[
                "hide",
                "cover.png",
                "-f",
                "prose.txt",
                "-c",
                "none",
                "--compress",
                choice,
                "--force",
                "--json",
            ],
        );
        let json = text(&ok(&out).stdout);
        let field = |name: &str| -> String {
            let start = json
                .find(&format!("\"{name}\":"))
                .unwrap_or_else(|| panic!("no {name} in {json}"))
                + name.len()
                + 3;
            json[start..]
                .split([',', '}'])
                .next()
                .unwrap()
                .trim_matches('"')
                .to_string()
        };
        assert_eq!(field("note_bytes"), prose.len().to_string(), "{choice}");
        let used = field("compression");
        if choice == "auto" {
            assert!(
                ["deflate", "zstd", "brotli"].contains(&used.as_str()),
                "auto picked {used}"
            );
        } else {
            assert_eq!(used, choice, "an explicit choice is used as asked");
        }
        embedded.insert(choice, field("embedded_bytes").parse::<usize>().unwrap());

        // Reveal needs no flag and says what it found.
        std::fs::remove_file(dir.path().join("prose.txt")).unwrap();
        let out = run(dir.path(), &["reveal", "cover.webp"]);
        ok(&out);
        assert!(
            text(&out.stderr).contains(&format!("compression {used}")),
            "{}",
            text(&out.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("prose.txt")).unwrap(),
            prose,
            "{choice}"
        );
    }
    let smallest = *embedded.values().min().unwrap();
    assert_eq!(
        embedded["auto"], smallest,
        "auto is never beaten: {embedded:?}"
    );
    assert!(embedded["none"] > 4 * smallest, "{embedded:?}");
}

#[test]
fn the_human_report_says_what_compression_did() {
    let dir = workdir();
    let prose = "It was the best of times, it was the worst of times. ".repeat(40);
    let out = run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-t",
            &prose,
            "-c",
            "none",
            "--compress",
            "brotli",
        ],
    );
    let err = text(&ok(&out).stderr);
    assert!(
        err.contains("note: 2120 bytes, ")
            && err.contains(" after Brotli (")
            && err.contains("% smaller)"),
        "{err}"
    );

    let out = run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-t",
            "hi",
            "-c",
            "none",
            "--compress",
            "none",
            "--force",
        ],
    );
    assert!(text(&ok(&out).stderr).contains("note: 2 bytes, stored uncompressed"));

    // Asked for an algorithm that cannot help: done as asked, cost shown.
    let out = run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-t",
            "hi",
            "-c",
            "none",
            "--compress",
            "zstd",
            "--force",
        ],
    );
    let err = text(&ok(&out).stderr);
    assert!(
        err.contains("after Zstandard (") && err.contains("bytes larger)"),
        "{err}"
    );

    let out = run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-t",
            "x",
            "-c",
            "none",
            "--compress",
            "lzma",
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("auto, none, deflate, zstd, brotli"));
}

#[test]
fn inspect_reports_size_and_capacity() {
    let dir = workdir();
    let out = run(dir.path(), &["inspect", "cover.png"]);
    let human = text(&ok(&out).stdout);
    assert!(human.starts_with("PNG  320 x 240"), "{human}");
    assert!(
        human.contains("--bits 1") && human.contains("28800") && human.contains("unlimited"),
        "{human}"
    );

    let out = run(dir.path(), &["inspect", "cover.png", "--json"]);
    let json = text(&ok(&out).stdout);
    assert!(json.starts_with(r#"{"format":"PNG","width":320,"height":240,"has_alpha":false,"lsb_bytes":[28800,57600],"robust_bytes":["#), "{json}");
}

#[test]
fn list_names_everything_the_parsers_accept() {
    let dir = workdir();
    let out = run(dir.path(), &["list"]);
    let listing = text(&ok(&out).stdout);
    for word in [
        "webp",
        "avif",
        "lsb",
        "robust",
        "meta",
        "aes-256-gcm",
        "xchacha20-poly1305",
        "chacha20-poly1305",
        "threefish-256",
        "threefish-512",
        "threefish-1024",
        "foxtrot",
        "dorado",
        "Argon2id",
        "light",
        "standard",
        "strong",
        "auto",
        "deflate",
        "zstd",
        "brotli",
        "Zstandard",
    ] {
        assert!(listing.contains(word), "missing {word}");
    }
    assert!(
        listing.contains("avif                  modes: robust, meta"),
        "{listing}"
    );
}

#[test]
fn help_and_version_work() {
    let dir = workdir();
    let out = run(dir.path(), &["--help"]);
    let help = text(&ok(&out).stdout);
    for word in ["hide", "reveal", "inspect", "list", "tui", "Examples:"] {
        assert!(help.contains(word), "missing {word}");
    }
    assert!(text(&ok(&run(dir.path(), &["--version"])).stdout).starts_with("katydid "));
}
