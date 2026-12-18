# P1 results

Dated 2026-12-18. Updated as the live checks are run.

## Confirmed

These are covered by offline tests that run on every `cargo test --workspace`.

- Fields of a reply that a provider lists in `keep` (for `litellm`: `thinking_blocks`) are collected from the stream deltas and stored on the assistant message under `_extras["llm.keep"]`, together with the name of the provider.
- Pieces that arrive as arrays are joined in order. Neighbouring `thinking` blocks become one block: their text is joined and the last signature that is not empty is used. Blocks of another kind stay whole.
- The kept fields go back as top-level keys of that assistant message, only to the provider that sent them, and only for fields the provider still lists in `keep`.
- When a request that carried kept fields is refused with a 400, the fields are removed from the conversation and the request is sent once more. This happens at most once per call. A 400 without kept fields in the request is final.
- With `cache` set to `cache_control`, the system message and the last message go out with a `cache_control: {"type": "ephemeral"}` marker on their last content block. The stored conversation is not changed.
- The cache counts the provider reports (`prompt_tokens_details.cached_tokens`, `cache_creation_input_tokens`) stay in the usage.
- A provider prints without its key and without the values of its headers.
- The status and the retry-after of an earlier request do not survive into a request that a `FETCH` hook answers.

## Not yet confirmed

- A real tool call through the user's own LiteLLM proxy. The test `live_tool_call_with_litellm` exists but has not been run; it runs only with `WAJA_LIVE=1`.
- The real shape of streamed `thinking_blocks`. The joining rule above is written from the LiteLLM documentation and from the test fixtures, not from a recorded stream. It has to be compared with the recorded cassette, and only matters if the alias is an Anthropic model with thinking turned on.
- The recorded cassette `crates/ext/tests/cassettes/litellm_tool_call.json`. It does not exist yet, so `the_recorded_litellm_tool_call_replays` returns without checking anything.
