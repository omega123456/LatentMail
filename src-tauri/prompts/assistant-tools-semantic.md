## semantic_search

Finds emails by meaning, even when they do not contain your exact words.

- Input:
  - `query` (text, required): the topic in plain words, 2 to 200 characters. Example: `roof repair quote`.
  - `filter` (text, optional): Gmail search words that narrow the results. Allowed words: `from:`, `to:`, `label:`, `is:unread`, `is:read`, `is:starred`, `has:attachment`, `after:`, `before:`, `newer_than:`, `older_than:`. No other words and no minus sign.
- Returns: at most 8 emails, best match first. Each one shows its reference number, date, sender, subject and the passage that matched.
- Use it when keyword searches found nothing, or when the question describes a topic loosely.
- Do not use it to count emails or to find the newest or oldest email. Use search_messages for that.
