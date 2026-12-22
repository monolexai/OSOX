# ox-auth

Authentication owner for OX runtime. Cargo package: ox-auth. Rust crate: ox_auth.
OSOX maintains this shared crate; OX product runtimes consume a pinned revision.

The runtime calls login, login_kind, logout, logout_provider,
login_provider_rows, list_stored and resolve_provider_auth from this crate.
Standalone CLI: ox-auth login, logout, providers and logged-in.

Credential storage defaults to ~/.ox/auth/auth.json. OX_HOME selects the root and
OX_AUTH_DIR explicitly preserves another owner directory. OX_AUTH_BACKEND=keyring
selects native credential custody in a root-scoped, versioned service; file stays
the default. Neither backend copies credentials nor falls back to the other.
No user credentials were copied into this repository.

`resolve_for_dispatch` captures request material with a nonsecret versioned
owner-selection ticket. `resolve_for_dispatch_with_expected` also fences OAuth
refresh against an expected selection. `admit_dispatch` serializes strict checks
with owner publication; same-selection token refresh is allowed while logout,
re-login and account changes invalidate earlier unsent tickets. Product policy
and receipt durability belong to the runtime.

OAuth client IDs and provider-required headers are compatibility identifiers,
not branding strings. Product-owned OAuth registrations are still separate work.
The auth catalog is broader than the runtime's implemented provider adapters.

See the [command reference](src/initiate/initiate.md).
