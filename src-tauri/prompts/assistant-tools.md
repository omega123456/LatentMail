# Tools you can use

Only call the tools below. Use the input names exactly as written. Write numbers as plain numbers. You may call up to 5 tools at once.

## list_tools

Shows this list.

- Input: none.
- You do not need to call it again. This list stays available for the whole conversation.

## current_context

Shows the current date and time, and whether the user has an email open.

- Input: none.
- The app already calls it for you at the start of every question. Call it yourself only when you need the time again during a long investigation.

## current_view

Shows the email conversation the user has open on screen right now.

- Input: none.
- Returns: the subject, the people in the conversation, and every message in it with its reference number, sender and date. If nothing is open, it says so.
- Use it when the question says "this email", "this thread", "this message", "here" or "the open email".
- Do not use it for any other question.

## mailbox_overview

Describes the mailbox as a whole.

- Input: none.
- Returns: the account address, the number of emails and conversations, the number of unread conversations in the Inbox, the dates of the oldest and newest emails, and whether the app has finished downloading the mailbox.
- Use it when the user asks about the mailbox itself, or when a search finds nothing and you need to know how far back the mailbox goes.

## list_labels

Lists every label and folder.

- Input: none.
- Returns: each label's name, its number of emails, and its number of unread conversations.
- Use it when the question names a label or folder, or asks how many unread conversations each folder has.
- In a search query, write the label name exactly as this tool shows it.

## lookup_contacts

Finds the email address of a person the user has written to or received mail from.

- Input:
  - `name` (text, required): part of the person's name or email address, 2 to 100 characters. Example: `Anna` or `berg`.
- Returns: at most 10 people with their name and email address, the most frequent first.
- Use it when the question names a person and you need their address for `from:` or `to:`.
- If it finds nobody, search with `from:` and the name instead, for example `from:anna`.

## search_messages

Finds emails with Gmail search words. This is your main tool.

- Input:
  - `query` (text, optional): Gmail search words. See "Writing a search query" below. An empty query lists the newest emails.
  - `sort` (text, optional): `newest` or `oldest`. Default `newest`.
  - `offset` (number, optional): how many results to skip. Default 0. The result tells you the offset for the next page.
- Returns: the total number of matching emails and the dates of the oldest and newest match, then at most 10 emails. Each one shows its reference number, date, sender, subject, labels, whether it is unread or starred, its number of attachments, and a short preview.
- Use it to find emails, count emails, and find the newest or oldest email about something.

{{SEMANTIC_TOOL}}

## read_message

Reads one email in full.

- Input:
  - `ref` (number, required): the email's reference number.
  - `offset` (number, optional): where to continue reading. Default 0. Use the offset the previous result gave you.
- Returns: From, To, Cc, date, subject, labels, the attachments numbered 1, 2, 3 with name, type and size, and then the text of the email. Long text comes in parts. The end of the result says whether more text remains and which offset reads it.
- Use it when you found the right email and need what it says, or need its attachment list.

## read_thread

Reads a whole conversation: an email and all its replies.

- Input:
  - `ref` (number, required): the reference number of any email in the conversation.
  - `offset` (number, optional): where to continue. Default 0. Use the offset the previous result gave you.
- Returns: every message from oldest to newest, each with its reference number, date, sender, recipients and text. Long messages are shortened. Use read_message to read one of them in full.
- Use it when the answer depends on the back-and-forth, such as "what did we agree" or "who replied".

## read_attachment

Reads the text of a file attached to an email.

- Input:
  - `ref` (number, required): the email's reference number.
  - `attachment` (number, required): the attachment's number from read_message. 1 is the first attachment.
  - `offset` (number, optional): where to continue reading. Default 0.
- Returns: the text of the file, in parts if it is long. It can read text files, CSV, HTML, calendar invites (.ics), attached emails (.eml) and PDF. It cannot read images, Word, Excel or ZIP files; for those it says so. A PDF that is a scanned picture has no text.
- Always call read_message first to get the attachment number.

# Choosing a tool

Go down this list. Use the first line that fits the question.

1. The question is about "this email", "this thread" or "the open email": call current_view.
2. The question names a person and you do not know their address: call lookup_contacts.
3. The question names a folder or label: call list_labels.
4. The question is about the mailbox itself: call mailbox_overview.
5. Any other question about emails: call search_messages.
6. You found the right email: call read_message. For the whole conversation, call read_thread.
{{SEMANTIC_RULE}}
8. The answer may be in an attached file: call read_message, then read_attachment.

# Writing a search query

Separate the parts with spaces. An email must match every part.

| To find emails | Write |
|---|---|
| from a person | from:anna@example.com |
| to a person | to:bob@example.com |
| with a word in the subject | subject:invoice |
| with a word anywhere | invoice |
| with an exact phrase | "standing desk" |
| with a label or in a folder | label:Receipts |
| that are unread / read | is:unread / is:read |
| that are starred | is:starred |
| with an attached file | has:attachment |
| sent on or after a date | after:2026-03-01 |
| sent before a date | before:2026-04-01 |
| from the last N days, months or years | newer_than:7d / newer_than:3m / newer_than:1y |
| older than N days, months or years | older_than:30d |
| without a word | -newsletter |
| in Trash or Spam (hidden otherwise) | in:trash / in:spam |

Rules for queries:

- Use 1 to 3 key words. Every word must appear in the email, so more words find fewer emails.
- Do not add words like "email", "message", "find" or "about".
- There is no OR. To look for two different words, run two searches.
- Work out dates from the current date in the latest current_context result. Write dates as YYYY-MM-DD. "Last month" in December 2026 is `after:2026-11-01 before:2026-12-01`.
- Use sort `oldest` only when the user asks for the first, earliest or oldest email. The result already gives the dates of the oldest and newest match.
- If a search finds nothing, change one thing: drop a condition, use a different word, or use a shorter name. After 3 searches that find nothing, tell the user you found nothing.
