//! The gate for what the registry says: the same checks for the window and the command line.

use auden_core::business::BusinessNumber;
use auden_store::{BusinessDb, KeyStore};

use crate::gate::{AiError, ApiKey, Endpoint, Gate};

/// A server on this computer needs neither consent nor a key.
pub fn gate_for(
    registry: &BusinessDb,
    number: &BusinessNumber,
    keys: &KeyStore,
) -> Result<Gate, AiError> {
    let settings = registry.ai_settings()?;
    if settings.server.is_empty() || settings.model.is_empty() {
        return Err(AiError::NotConfigured);
    }
    let endpoint = Endpoint::parse(&settings.server)?;
    if !endpoint.is_local() && !registry.ai_book(number)?.consent {
        return Err(AiError::NoConsent);
    }
    let key = keys.key_for(&settings.server)?;
    if key.is_none() && !endpoint.is_local() {
        return Err(AiError::NoKey);
    }
    let key = key.map(|key| ApiKey::new(key.reveal()));
    Ok(Gate::new(endpoint, settings.model, key))
}
