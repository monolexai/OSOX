ox-auth — authentication owner for OX runtime

Usage:
  ox-auth login [provider] [--api-key]
  ox-auth logout [provider]
  ox-auth providers
  ox-auth logged-in
  ox-auth bearer [provider] [--print]
  ox-auth standby-key <save|status|delete> <provider> [--org <reference>]

login defaults to xai. bearer checks credential availability without printing
the credential; --print requires a terminal and is an explicit secret-output action.
Credentials and refresh locks default to ~/.ox/auth (auth.json).
OX_HOME selects the OX root; OX_AUTH_DIR explicitly selects another auth directory.
OX_AUTH_BACKEND=file (default) uses auth.json. OX_AUTH_BACKEND=keyring opts into
native credential custody scoped to the same auth root. This uses macOS Keychain,
Windows Credential Manager or Linux Secret Service. Backend selection never
copies credentials or falls back to another backend. A missing keyring entry is
missing authentication; access/update/readback failures are explicit errors.
Environment credentials retain their documented precedence over stored auth.
Windows Credential Manager keeps small stores in the existing native entry.
Larger stores use native credential entries in alternating sets. OX publishes
the selected set after its parts have been written. Use an updated runtime for
a Windows keyring store that exceeds the native single-entry size.
standby-key saves an API key in the provider's default records.v2 slot or the
slot named by --org, using the selected custody backend. It prompts without
echo. Lookup also supports records.v1 slots associated with the stored OAuth
selection. An eligible native xAI request can use the default standby key after
a qualifying provider rejection. Removing only OAuth promotes an available
default key.
Set OX_AUTH_DIR to the directory containing the credentials you want to use.
The provider catalog describes authentication support, not runtime adapter support.
