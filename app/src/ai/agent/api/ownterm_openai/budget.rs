use std::collections::HashMap;
use std::env::{self, VarError};
use std::sync::{LazyLock, Mutex};

use super::selection::LiveAttempt;
use ownterm_provider::ApiProtocol;

use ownterm_provider::{catalog_models, endpoint_url_for_protocol, find_preset};

const MAX_SESSIONS: usize = 4096;
const MICROS_PER_USD: u64 = 1_000_000;
const TOKENS_PER_RATE: u128 = 1_000_000;
const INVALID_LIMIT: &str =
    "OWNTERM_SESSION_BUDGET_USD must be a nonnegative USD amount with up to six decimal places.";
const UNPRICED: &str =
    "Cannot enforce the session budget without a verified price for this model and endpoint.";
const UNAVAILABLE: &str = "Session budget accounting unavailable. Request blocked.";
const EXCEEDED: &str = "Session budget exceeded. Further requests are blocked for this session.";

static LEDGER: LazyLock<Budget> = LazyLock::new(Budget::default);

#[derive(Clone, Copy, Debug)]
pub(super) struct Policy {
    pub(super) session: Option<u64>,
    pub(super) limit: u64,
}

impl Policy {
    pub(super) fn prepare(
        self,
        spec: &LiveAttempt,
        body: &mut serde_json::Value,
    ) -> Result<Quote, &'static str> {
        let cap = super::ANTHROPIC_DEFAULT_MAX_TOKENS;
        let quote = Quote::for_target(&spec.provider_id, &spec.model, spec.endpoint.as_str(), cap)?;
        if quote.input_rate != 0 || quote.output_rate != 0 {
            match spec.protocol {
                ApiProtocol::OpenAiChatCompletions => {
                    body["max_completion_tokens"] = cap.into();
                    body["stream_options"] = serde_json::json!({"include_usage": true});
                }
                ApiProtocol::OpenAiResponses => body["max_output_tokens"] = cap.into(),
                ApiProtocol::AnthropicMessages => body["max_tokens"] = cap.into(),
            }
        }
        Ok(quote)
    }

    pub(super) fn reserve(self, quote: Quote) -> Result<Reservation<'static>, &'static str> {
        LEDGER.reserve(self.session, self.limit, quote)
    }
}

pub(super) fn session_limit() -> Result<Option<u64>, &'static str> {
    match env::var("OWNTERM_SESSION_BUDGET_USD") {
        Ok(value) => parse_limit(&value).map(Some),
        Err(VarError::NotPresent) => Ok(None),
        Err(VarError::NotUnicode(_)) => Err(INVALID_LIMIT),
    }
}

fn parse_limit(value: &str) -> Result<u64, &'static str> {
    let value = value.trim();
    let (whole, fraction) = match value.split_once('.') {
        Some((_, "")) => return Err(INVALID_LIMIT),
        Some(parts) => parts,
        None => (value, ""),
    };
    if whole.is_empty()
        || fraction.len() > 6
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(INVALID_LIMIT);
    }
    let dollars = whole.parse::<u64>().map_err(|_| INVALID_LIMIT)?;
    let micros = fraction
        .bytes()
        .fold(0_u64, |n, b| n * 10 + u64::from(b - b'0'))
        * 10_u64.pow(6 - fraction.len() as u32);
    dollars
        .checked_mul(MICROS_PER_USD)
        .and_then(|amount| amount.checked_add(micros))
        .ok_or(INVALID_LIMIT)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Quote {
    input_rate: u64,
    output_rate: u64,
    context: u32,
    output_limit: u32,
}

impl Quote {
    pub(super) fn for_target(
        provider: &str,
        model: &str,
        endpoint: &str,
        output_limit: u32,
    ) -> Result<Self, &'static str> {
        let preset = find_preset(provider)
            .filter(|p| p.id == provider)
            .ok_or(UNPRICED)?;
        let canonical =
            endpoint_url_for_protocol(preset.default_base_url.ok_or(UNPRICED)?, preset.protocol)
                .map_err(|_| UNPRICED)?;
        if canonical.as_str() != endpoint || output_limit == 0 {
            return Err(UNPRICED);
        }
        let entry = catalog_models()
            .iter()
            .find(|entry| entry.provider == provider && entry.id == model && entry.price_exact)
            .ok_or(UNPRICED)?;
        if entry.context_tokens == 0
            || (!preset.is_local && entry.input_micros == 0 && entry.output_micros == 0)
        {
            return Err(UNPRICED);
        }
        Ok(Self {
            input_rate: entry.input_micros.try_into().map_err(|_| UNPRICED)?,
            output_rate: entry.output_micros.try_into().map_err(|_| UNPRICED)?,
            context: entry.context_tokens,
            output_limit,
        })
    }

    fn cost(self, input: u64, output: u64) -> u128 {
        // Catalog rates are nonnegative i64 microdollars per million tokens.
        (u128::from(input) * u128::from(self.input_rate)
            + u128::from(output) * u128::from(self.output_rate))
        .div_ceil(TOKENS_PER_RATE)
    }
}

#[derive(Debug, Default)]
struct Balance {
    committed_and_pending: u128,
    exceeded: bool,
}

#[derive(Debug, Default)]
pub(super) struct Budget {
    sessions: Mutex<HashMap<u64, Balance>>,
}

impl Budget {
    pub(super) fn reserve(
        &self,
        session: Option<u64>,
        limit_micros: u64,
        quote: Quote,
    ) -> Result<Reservation<'_>, &'static str> {
        let session = session
            .filter(|id| *id != 0)
            .ok_or("Session budget requires a terminal session ID.")?;
        let limit = u128::from(limit_micros);
        let reserved = quote.cost(quote.context.into(), quote.output_limit.into());
        let mut sessions = self.sessions.lock().map_err(|_| UNAVAILABLE)?;
        if sessions.len() >= MAX_SESSIONS && !sessions.contains_key(&session) {
            return Err("Session budget table full. No existing balances were removed.");
        }
        if reserved > limit {
            return Err("The maximum cost of this request exceeds the session budget.");
        }
        let balance = sessions.entry(session).or_default();
        if balance.exceeded {
            return Err(EXCEEDED);
        }
        if balance.committed_and_pending > limit - reserved {
            return Err("Not enough session budget remaining for this request.");
        }
        balance.committed_and_pending += reserved;
        Ok(Reservation {
            budget: self,
            session,
            limit,
            quote,
            reserved,
        })
    }
}

/// Dropping an unsettled reservation retains its full cost. A canceled or interrupted stream may
/// still be billed by the provider, even when no response reached the client.
#[must_use]
#[derive(Debug)]
pub(super) struct Reservation<'a> {
    budget: &'a Budget,
    session: u64,
    limit: u128,
    quote: Quote,
    reserved: u128,
}

impl Reservation<'_> {
    pub(super) fn settle(self, input: u64, output: u64) -> Result<(), &'static str> {
        let cost = self.quote.cost(input, output);
        let mut sessions = self.budget.sessions.lock().map_err(|_| UNAVAILABLE)?;
        let balance = sessions.get_mut(&self.session).ok_or(UNAVAILABLE)?;
        balance.committed_and_pending = balance
            .committed_and_pending
            .checked_sub(self.reserved)
            .ok_or(UNAVAILABLE)?
            .saturating_add(cost);
        if balance.committed_and_pending > self.limit {
            balance.exceeded = true;
            return Err(EXCEEDED);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
