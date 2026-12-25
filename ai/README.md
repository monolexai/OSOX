# monolex-ai

OX uses Rust for model discovery, login and streamed requests.

## Where model names come from

The model picker starts with the selected OX list, merges per-account results
from provider discovery and then applies the user's `models.json`. An account
can expose models newer than the build. A listing is not a promise of access.

[Offline records](src/providers/offers.tsv) contain metadata from
[models.dev](https://models.dev/api.json), [OpenRouter](https://openrouter.ai/api/v1/models)
and [Vercel AI Gateway](https://ai-gateway.vercel.sh/v1/models).
See the [data license](../NOTICE). Each line holds provider, model ID, context
and output limits in tokens, flags, four prices per million tokens (input,
output, cache read, cache write) and display name. Flags identify image input
(`i`), reasoning (`r`), tool support (`t`) or lack of tool support (`n`).
Blank values mean the source did not report that field.

OX chooses the transport and address in [Rust](src/providers/offline.rs).
The directory cannot redirect a request. [Older identifiers](src/providers/continuity.txt)
let OX resolve a saved selection without advertising it as a current offer.

```
monolex-ai/src
-----------------------------------------------
lib.rs
types.rs
models.rs
env_api_keys.rs
auth/                 (ox-auth in ../auth)
api/openai_completions.rs
api/anthropic_messages.rs
api/<family>.rs
providers/all.rs
providers/groq.rs
providers/<id>.rs
```

`complete("xai", …)` is the LOOP_OK path (`openai-completions`).
The [authentication crate](../auth/src/oauth) handles provider sign-in.

The current Bedrock adapter is text-only. Rich `complete_turn`/`stream_turn`
inputs (tool definitions/history, images, opaque provider continuity, non-text
roles, or requested thinking other than off) return Usage before credential
resolution or HTTP. They are not silently flattened. Plain system/user/assistant
text remains supported. This refusal is not implementation of Bedrock tool turns.

CLI:

```
monolex-runtime-ai list
monolex-runtime-ai login [provider]
monolex-runtime-ai logout [provider]
monolex-runtime-ai complete xai grok-4-latest "hello"
```

A new provider: add `providers/<id>.rs` and one line in `providers/all.rs`.
A new API family: add `api/<family>.rs` and a `Api` variant.
