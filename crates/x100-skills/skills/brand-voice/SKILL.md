---
name: brand-voice
description: Find or write the brand voice for every visible string (headings, buttons, errors, empty states) and cut copy to the fewest plain words.
version: 1
---

# Brand voice

One speaker for every string. Get the voice first, then cut.

## Find or stand in

1. Read `brand/voice.md`, `brand/README.md`, the repository's prose and any copy the user supplied. Reuse the user's own terms.
2. None found, and the work is public or client-facing: ask once for three traits, the audience and a writing sample, or whether a stand-in is fine. If no one can answer, stand in.
3. Anything else (internal tool, prototype, autonomous run): do not ask. Infer a stand-in from what is known of the user, the audience, the repository's prose and the prompt's wording. Save it as `brand/voice.md` with `Status: stand-in` and report it in one line.

## `brand/voice.md`

One page:

```markdown
# Voice: <project>
Status: stand-in | provided
Audience: <who reads, what they already know>
Traits: <direct, not abrupt> / <exact, not academic> / <calm, not stiff>
Use: <one term per concept, plain verbs>
Avoid: <hype, vague verbs, synonyms for one thing>
Examples: headline, primary button, empty state, error, confirmation (real strings)
```

- Pair every trait with its anti-trait.
- Voice stays fixed, tone flexes: more character in headlines, plain and calm in forms, billing and errors.
- Avoid the generic default (wry, modest, calling itself calm or honest).

## Words

- One word per concept.
- Facts over adjectives. Cut hype (`seamless`, `elevate`, `unlock`, `powerful`, `effortless`, `next-generation`, `all-in-one`) and virtue words (`honest`, `thoughtful`, `crafted`). Give the mechanism, number or unit.
- No tics: two-fragment headings, "not X but Y", "No A. No B.", rhetorical questions, closing quips.
- Never invent proof: quotes, counts, ratings, origin stories. A missing fact means no claim.
- Sentence case. No exclamation marks, all-caps labels or filler openers.

## Strings

- Heading: names the thing or outcome, 2 to 7 words.
- Navigation: one or two word nouns, identical on every screen.
- Button: verb and object. Never `Submit`, `Click here`, `Learn more`.
- Empty state: what is missing, and the one next action.
- Error: what failed and how to fix it, never blaming. No stock framework messages.
- Confirmation: what happened, in the button's words.
- Chart or table title: the metric and unit, or the takeaway.

Which labels to omit is decided by `design`.

## Examples

| Surface | Bad | Good |
|---|---|---|
| Button | `Submit` | `Send invoice` |
| Empty state | `Nothing to see here yet! Your workspace is ready to unlock productivity.` | `No reports yet.` and a `Create report` button |
| Error | `Error 422: Validation failed for input payload.` | `Enter a valid date (YYYY-MM-DD).` |
| Marketing | `Effortlessly elevate your team with seamless, next-generation scheduling.` | `Shift scheduling for 10 to 80 staff.` |
