# Runtime socket directory

`OX_RUNTIME_SOCKET_DIR` explicitly selects the root RPC socket directory for
consumers using the checked path APIs. It is independent of `OX_HOME`, the
coding-agent session directory and `OX_AUTH_DIR`. Keep account HOME unchanged.
An absent override retains the existing `<OX_HOME>/runtime/sockets` spelling;
an explicit invalid override is an error rather than another namespace.

Use one absolute, user-owned private directory for each environment. The native
listener continues to own filesystem custody, root identity, its socket and
departed-only cleanup. Discovery reads the same selected directory. Existing
running roots retain their original endpoints; changing the setting applies to
new processes and does not move conversation or credential files.

The checked bind-path helper counts encoded pathname bytes against the native
Unix limit and names the runtime setting in its recovery message. A private
data directory can be perfectly valid while its derived socket exceeds that
limit. Select a short private runtime directory in that case; do not shorten
data/auth locations, spoof HOME, or substitute stdio acceptance for an
interactive root. The legacy PathBuf APIs retain their public contract.

This contract requires shared protocol/discovery and runtime consumer source
qualification, a coherent packaged composition, and installed private New /
read / response acceptance. Source tests alone do not establish those cells.
