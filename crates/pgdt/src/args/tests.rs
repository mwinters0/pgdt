use super::*;

/// The `--strict-identity` grammar, both ways: what a selection binds, and
/// that `advisory` and `none` are exclusive rather than overrides — naming
/// either beside another term is a contradiction, and a contradiction is
/// refused rather than resolved (`docs/design/decisions.md`, "D60" is the
/// precedent for refusing at the flag). Every selection reads back as the
/// one it is, its terms in one order.
#[test]
fn the_strict_identity_selection_is_read_and_its_contradictions_refused() {
    let binds = |text: &str| parse_strict_identity(text).unwrap();
    assert_eq!(binds("time"), StrictIdentity::binding(true, false));
    assert_eq!(binds("location"), StrictIdentity::binding(false, true));
    assert_eq!(binds("time,location"), StrictIdentity::binding(true, true));
    assert_eq!(binds("location, time"), StrictIdentity::binding(true, true));
    assert_eq!(binds("none"), StrictIdentity::NONE);
    assert_eq!(binds("advisory"), StrictIdentity::ADVISORY);
    // The in-flight check is on under every selection but `none`.
    assert!(binds("time").in_flight() && binds("location").in_flight());
    assert!(binds("advisory").in_flight());
    assert!(!binds("none").in_flight());
    for text in ["time", "location", "time,location", "advisory", "none"] {
        assert_eq!(binds(text).to_string(), text, "a selection reads back as written");
    }
    // What the bare flag means, spelled as clap substitutes it (the test
    // below reads the attribute).
    assert_eq!(binds("time,location"), StrictIdentity::binding(true, true));

    assert!(parse_strict_identity("none,time").is_err(), "`none` is exclusive");
    assert!(parse_strict_identity("advisory,time").is_err(), "`advisory` is exclusive");
    assert!(parse_strict_identity("advisory,none").is_err(), "and so is the pair");
    let unknown = parse_strict_identity("path").unwrap_err();
    assert!(unknown.contains("`advisory`"), "an unknown term names the four: {unknown}");
    assert!(parse_strict_identity("time,").is_err(), "an empty term is not silence");
    assert!(parse_strict_identity("").is_err());
}

/// A command flattening [`IdentityArgs`] as every subcommand does, beside the
/// `--source` its attribute requires.
#[derive(clap::Parser)]
struct Flattened {
    // Read by nothing but the attribute's `requires`.
    #[allow(dead_code)]
    #[arg(long)]
    source: Option<String>,
    #[command(flatten)]
    identity: IdentityArgs,
}

/// The bare flag is `time,location`, stated once — in the attribute — and
/// read back here, so what it binds is pinned.
#[test]
fn the_bare_strict_identity_flag_binds_both_terms() {
    use clap::Parser;
    let flattened = Flattened::try_parse_from(["pgdt", "--source", "d.sql", "--strict-identity"])
        .expect("the flag takes no value");
    assert_eq!(flattened.identity.resolve(), StrictIdentity::binding(true, true));

    let flattened = Flattened::try_parse_from(["pgdt", "--source", "d.sql"]).unwrap();
    assert_eq!(flattened.identity.resolve(), StrictIdentity::ADVISORY);
}

/// **`--chunk-size` reads a byte amount as `--memory` does**: a bare number is
/// bytes and a binary unit follows it, and zero, a negative or a fraction of a
/// byte is refused.
#[test]
fn a_chunk_size_takes_a_binary_unit_and_never_zero() {
    assert_eq!(parse_chunk_size("1"), Ok(1));
    assert_eq!(parse_chunk_size("65536"), Ok(65536));
    assert_eq!(parse_chunk_size("64k"), Ok(64 << 10));
    assert_eq!(parse_chunk_size("4MiB"), Ok(4 << 20));
    assert_eq!(parse_chunk_size("0.5m"), Ok(512 << 10));
    assert!(parse_chunk_size("0").unwrap_err().contains("read nothing"));
    assert!(parse_chunk_size("0k").unwrap_err().contains("read nothing"));
    for refused in ["-1", "1.5", "4x", ""] {
        assert!(parse_chunk_size(refused).is_err(), "{refused}");
    }
}

/// `--checkpoint-budget` takes a percentage or `none`, and its help names the
/// default the library places checkpoints within.
#[test]
fn the_checkpoint_budget_is_a_share_and_its_help_names_the_default() {
    use clap::CommandFactory;
    #[derive(clap::Parser)]
    struct Budgeted {
        #[command(flatten)]
        budget: BudgetArgs,
    }
    let stated = |args: &[&str]| {
        let args = std::iter::once("pgdt").chain(args.iter().copied());
        <Budgeted as clap::Parser>::try_parse_from(args).map(|b| b.budget.checkpoint_budget)
    };
    assert_eq!(stated(&[]).unwrap(), None);
    assert_eq!(
        stated(&["--checkpoint-budget", "2.5%"]).unwrap(),
        Some(CheckpointBudget::basis_points(250))
    );
    assert_eq!(stated(&["--checkpoint-budget", "none"]).unwrap(), Some(CheckpointBudget::NONE));
    assert!(stated(&["--checkpoint-budget", "10"]).is_err(), "bytes or a share, unsaid");
    let help = Budgeted::command().render_long_help().to_string();
    assert!(help.contains(&format!("Left unstated, {},", CheckpointBudget::DEFAULT)), "{help}");
}
