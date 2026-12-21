use std::sync::Barrier;

use super::{Budget, MAX_SESSIONS, Quote, parse_limit};

fn quote() -> Quote {
    Quote {
        input_rate: 1_000_000,
        output_rate: 2_000_000,
        context: 8,
        output_limit: 2,
    }
}

#[test]
fn budget_decimal_amounts_are_exact_and_fail_closed() {
    for (text, expected) in [
        ("0", 0),
        ("0.000001", 1),
        (" 1.02 ", 1_020_000),
        ("00004.1", 4_100_000),
        ("18446744073709.551615", u64::MAX),
    ] {
        assert_eq!(parse_limit(text), Ok(expected));
    }
    for text in [
        "",
        " ",
        "0.",
        ".1",
        "+1",
        "-0",
        "1.2.3",
        "0.0000001",
        "1e9",
        "NaN",
        "1,23",
        "0.é",
        "18446744073709.551616",
        "18446744073710",
        "18446744073709551616",
    ] {
        assert!(parse_limit(text).is_err(), "{text}");
    }
}

#[test]
fn budget_requires_a_canonical_priced_target() {
    let endpoint = "http://127.0.0.1:11434/v1/chat/completions";
    let local = Quote::for_target("ollama", "llama3.3", endpoint, 64).unwrap();
    let budget = Budget::default();
    budget
        .reserve(Some(1), 0, local)
        .unwrap()
        .settle(64, 32)
        .unwrap();
    for (provider, model, url, output) in [
        ("ollama", "llama3.3", endpoint, 0),
        ("ollama", "unlisted", endpoint, 64),
        ("OLLAMA", "llama3.3", endpoint, 64),
        (
            "ollama",
            "llama3.3",
            "https://example.invalid/v1/chat/completions",
            64,
        ),
        (
            "ollama",
            "llama3.3",
            "http://127.0.0.1:11434/v1/chat/completions?api-version=1",
            64,
        ),
        ("compatible", "llama3.3", endpoint, 64),
    ] {
        assert!(Quote::for_target(provider, model, url, output).is_err());
    }
    if !ownterm_provider::local_only() {
        let openai = Quote::for_target(
            "openai",
            "gpt-4o-mini",
            "https://api.openai.com/v1/chat/completions",
            1024,
        )
        .unwrap();
        assert_eq!(openai.cost(1_000_000, 1_000_000), 750_000);
        assert_eq!(openai.cost(1, 1), 1);
        let uncertain = ownterm_provider::catalog_models()
            .iter()
            .find(|entry| entry.provider == "anthropic" && !entry.price_exact)
            .unwrap();
        assert!(
            Quote::for_target(
                "anthropic",
                &uncertain.id,
                "https://api.anthropic.com/v1/messages",
                1024
            )
            .is_err()
        );
    }
}

#[test]
fn budget_retains_unsettled_attempts_and_accounts_for_tool_retries() {
    let budget = Budget::default();
    for session in [None, Some(0)] {
        assert!(budget.reserve(session, 24, quote()).is_err());
    }
    assert!(budget.reserve(Some(1), 11, quote()).is_err());
    {
        let _canceled = budget.reserve(Some(1), 24, quote()).unwrap();
    }
    let retry = budget.reserve(Some(1), 24, quote()).unwrap();
    assert!(budget.reserve(Some(1), 24, quote()).is_err());
    retry.settle(0, 0).unwrap();
    budget
        .reserve(Some(1), 24, quote())
        .unwrap()
        .settle(1, 1)
        .unwrap();
    assert!(budget.reserve(Some(1), 24, quote()).is_err());
    budget
        .reserve(Some(2), 24, quote())
        .unwrap()
        .settle(8, 2)
        .unwrap();
}

#[test]
fn budget_excess_usage_cannot_wrap_or_be_erased_by_a_later_refund() {
    let budget = Budget::default();
    let first = budget.reserve(Some(9), 24, quote()).unwrap();
    let second = budget.reserve(Some(9), 24, quote()).unwrap();
    assert!(first.settle(9, 2).is_err());
    second.settle(0, 0).unwrap();
    assert!(budget.reserve(Some(9), u64::MAX, quote()).is_err());

    let extreme = Quote {
        input_rate: i64::MAX as u64,
        output_rate: i64::MAX as u64,
        ..quote()
    };
    let reservation = budget.reserve(Some(10), u64::MAX, extreme).unwrap();
    assert!(reservation.settle(u64::MAX, u64::MAX).is_err());
    assert!(budget.reserve(Some(10), u64::MAX, quote()).is_err());
}

#[test]
fn budget_parallel_requests_cannot_spend_the_same_balance() {
    let budget = Budget::default();
    let barrier = Barrier::new(8);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    budget.reserve(Some(1), 24, quote()).is_ok()
                })
            })
            .collect();
        let accepted = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .filter(|ok| *ok)
            .count();
        assert_eq!(accepted, 2);
    });
}

#[test]
fn budget_session_capacity_never_evicts_existing_spend() {
    let budget = Budget::default();
    for session in 1..=MAX_SESSIONS as u64 {
        let _pending = budget.reserve(Some(session), 12, quote()).unwrap();
    }
    assert!(
        budget
            .reserve(Some(MAX_SESSIONS as u64 + 1), 12, quote())
            .is_err()
    );
    assert!(budget.reserve(Some(1), 12, quote()).is_err());
    assert_eq!(budget.sessions.lock().unwrap().len(), MAX_SESSIONS);
}
