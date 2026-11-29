//! Session-stable optional extension profile registration (§6.4, §11, §15).
//!
//! The registration API is deliberately optional-only: required extensions without a fallback
//! need profile-specific lifecycle code like Terminal, while Task 31 only needs a placeholder
//! extension whose Standard Widget subtree remains usable by a base client.
//!
//! The retained metrics profile `io.github.aizlabs.srui.metrics/1` (PX-071 spec 3.2 N1) is
//! optional only and advertised in at most one major per session; [`srui_sdk::metrics::check_registration`]
//! refuses any other registration of that profile name here, so no path can advertise it twice or
//! as required. Every other profile name is unaffected.

use std::collections::HashSet;

use srui_protocol::{ExtensionNamespaceMapping, TERMINAL_PROFILE_URI};
use srui_sdk::metrics::{check_registration, metrics_profile_v1, MetricsNamespace};
use srui_semantic_tree::Profile;

use super::{Session, SessionError};

/// Allocates the lowest unused nonzero session namespace.
pub(crate) fn next_extension_namespace(
    existing: &[ExtensionNamespaceMapping],
) -> Result<u32, SessionError> {
    let used: HashSet<u32> = existing
        .iter()
        .map(|mapping| mapping.namespace_id)
        .collect();
    let mut candidate = 1_u32;
    loop {
        if !used.contains(&candidate) {
            return Ok(candidate);
        }
        candidate = candidate.checked_add(1).ok_or_else(|| {
            SessionError::InvalidInput("extension namespace space exhausted".to_string())
        })?;
    }
}

impl Session {
    /// Registers a fallback-capable optional extension before any client negotiates (§11.1, §15).
    ///
    /// Repeated registration is idempotent. Standard widgets keep namespace 0, and Terminal uses
    /// [`Session::create_terminal_node`] because its PTY/profile changes need rollback together.
    pub fn register_optional_extension_profile(
        &self,
        profile: Profile,
    ) -> Result<u32, SessionError> {
        if profile == Profile::standard_widgets_v1() {
            return Err(SessionError::InvalidInput(
                "org.srui.standard-widgets/1 is permanently assigned to namespace 0".to_string(),
            ));
        }
        if profile == Profile::terminal_v1() {
            return Err(SessionError::InvalidInput(format!(
                "{TERMINAL_PROFILE_URI} must be registered through create_terminal_node"
            )));
        }

        let mut guard = self.inner.lock().map_err(|_| SessionError::LockPoisoned)?;
        if guard.attached_connections > 0 || guard.has_negotiated {
            return Err(SessionError::InvalidInput(
                "extension profiles must be registered before any client attaches or handshakes"
                    .to_string(),
            ));
        }
        // N1 first, so the metrics profile reports its own rule even when it is also required.
        check_registration(
            &profile,
            &guard.capabilities.required,
            &guard.capabilities.optional,
        )
        .map_err(|violation| SessionError::InvalidInput(violation.to_string()))?;
        if guard.capabilities.required.contains(&profile) {
            return Err(SessionError::InvalidInput(format!(
                "profile {profile} is already required and cannot also be optional"
            )));
        }

        let uri = profile.to_string();
        if let Some(namespace_id) = guard
            .extension_namespaces
            .iter()
            .find(|mapping| mapping.extension_uri == uri)
            .map(|mapping| mapping.namespace_id)
        {
            guard.capabilities.optional.insert(profile);
            return Ok(namespace_id);
        }

        let namespace_id = next_extension_namespace(&guard.extension_namespaces)?;
        guard.capabilities.optional.insert(profile);
        guard.extension_namespaces.push(ExtensionNamespaceMapping {
            extension_uri: uri,
            namespace_id,
        });
        Ok(namespace_id)
    }

    /// Registers `io.github.aizlabs.srui.metrics/1` as an optional profile and returns its
    /// session-assigned namespace (PX-071 spec 3.2 N1, §15).
    ///
    /// Build one [`srui_sdk::metrics::MetricsProfile`] from the result for the session's lifetime,
    /// and register that same `Arc` with [`Session::add_commit_validator`] before writing any
    /// profile content: the session then refuses a commit that breaks a profile rule on every
    /// commit path, and the profile's ledger (which keeps series ids unique and graph creations
    /// counted) advances only for admitted commits (PX-072-G01). A profile transaction on a
    /// session that does not validate with its profile is refused.
    pub fn register_metrics_profile(&self) -> Result<MetricsNamespace, SessionError> {
        self.register_optional_extension_profile(metrics_profile_v1())
            .map(MetricsNamespace::new)
    }
}
