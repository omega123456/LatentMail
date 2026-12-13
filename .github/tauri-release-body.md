### Features

- The AI assistant is rebuilt as a full agent harness that replaces the earlier messaging model. It answers by calling tools such as search and the current date and time, and streams its reasoning and multi-part answers.
- The assistant shows its steps, including reasoning, as it works.
- Thinking can be turned on or off for each request from the chat controls, overriding the account default.
- The assistant panel shows how much of the model's context window the chat is using, with a warning when it nears the limit.
- A "Waiting for the model…" status replaces the typing caret while the model is working.
- Citations in assistant answers appear as clickable source cards.

### Fixes

- The assistant no longer runs the same search twice in one round.

### Improvements

- Search results include the date span and sort order, so the assistant can tell whether a narrower query really narrowed the results.
- When searches stop turning up new results, the assistant is steered to a final answer instead of searching on.
- Tables and headings in assistant answers render in the chat.
- Date, time and open-email context is fetched when needed instead of sent with every message, which lowers token use on follow-up questions.

See release assets for the Windows installers, updater package, and unsigned macOS disk image.
