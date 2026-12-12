# Search and context

Search metadata comes from tool manifests and installed plugins. Do not maintain a separate frontend catalog. Index canonical/short names, aliases, descriptions, curated phrases, verbs, nouns, input/output types, category, and documentation examples. The first release can use local token, prefix, edit-distance, and phrase matching; no remote LLM is required.

## Ranking

Rank exact tool ID/name and strong phrase matches above fuzzy matches. Combine token coverage/order, alias and natural phrase matches, action/object compatibility, compatible current inputs, recently used tools, favorites, and frequency. Favorites and usage improve a weak match but never bury an exact result. Keep exact long-tail tools reachable even when they have no usage history. Calculator expressions and future quick parameters use explicit parsers with a normal tool fallback.

Search should remain local and effectively instant. Build indexes off the UI path, update incrementally when registry/aliases/history change, and measure p95 query latency for the full catalog. Keep score features inspectable in diagnostics and test representative utterances such as “join document”, “make jpg smaller”, “video audio”, and “qr screen”.

### Learning from use (1.3.0)

`search::rank` sorts by (match kind, learned pick strength, fine relevance, favorite + frecency, name). The match kind
bands `relevance`: exact name or alias, whole words in the title or keywords, parts of words or every word somewhere,
near spellings. Bands are monotone in relevance, so with no history the order is unchanged. Inside a band, a tool picked
before for the same words (`picks` table, twice the weight) or for a longer search starting with them (`col` after
`color`) comes first; then the finer relevance; then favorites; then frecency (`storage::frecency`: runs and picks,
weighted 1.0 within 4 days down to 0.1 after 90). Picks store only short search words (`search::pick_key`: up to 5
words, 40 characters; never typed expressions or security tools), at most 500 rows, cleared with
`Storage::clear_learning` (Settings › Privacy).

## Context

On invocation, inspect only locally available and user-approved context, such as clipboard MIME type, selected files, active-window metadata, or recent screen result. Context inspection is on demand; there is no continuous remote clipboard analysis. Clipboard history is a separate opt-in feature with expiry and exclusions. Context suggestions explain why they appeared and never auto-open a URL or destructive action.

The search resolver combines context with query results. A copied JSON value can suggest formatting/conversion, a URL can suggest download or redirect inspection, and an image can suggest resize/OCR/QR actions. Sensitive values must not be copied into search logs or analytics.
