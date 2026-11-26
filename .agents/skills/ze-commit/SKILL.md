---
name: ze-commit
description: Draft, review, and create Conventional Commits with plain English subjects that explain what becomes possible or what gets fixed. Use when preparing commit messages or committing changes.
---

# Ze Commit

Write commit messages in English. Make the subject understandable to a person who has not read the diff: explain the capability, corrected behavior, or practical benefit of the change. Put technical details in the optional body.

Follow [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/), with the writing rules below.

## Understand the change

- Read `AGENTS.md` and any applicable repository instructions or commit validation settings. Use established types, scopes, and length limits where configured, while keeping the message in English and the subject plain and readable.
- Inspect the actual changes and their context. When committing, review the staged diff; it is the source of truth for what the commit contains. Do not describe unrelated unstaged work, and never stage temporary files from `temp/`.
- Identify what a user can do after the change, what problem stops happening, or what becomes easier. For internal maintenance, describe the benefit to developers or agents without inventing a product feature.
- Check whether the change belongs to a GitHub issue (ZeMeal follows Issues Driven Development). Include issue references only when verified and supported by the commit.
- Keep each commit focused on a coherent change. Separate unrelated changes when authorized; do not split a feature from the tests or documentation needed to understand it.

## Format the message

```text
type(scope): plain English outcome

- Optional explanation of why the change matters and how it works.

Optional footers.
```

The scope, body, and footers are optional. Use a lowercase type:

- `feat` for a new capability.
- `fix` for corrected behavior.
- `perf` for improved speed or resource use.
- `refactor` for restructuring without changing behavior.
- `docs`, `test`, `build`, `ci`, or `chore` for their respective kinds of work, following repository conventions.

Choose a short scope that names the affected area when it helps the reader (for example `cart`, `search`, `map`, `ui`, `cli`, `providers`, `share`, `state`, or `skills`). Omit it when it adds no useful information. Do not label internal maintenance as a feature just to make the subject sound more useful.

Mark incompatible changes with `!` immediately before the colon, a `BREAKING CHANGE:` footer, or both. Explain what becomes incompatible and how affected users can adapt. If using `!` without that footer, make the breaking change clear in the subject.

## Write the subject

- Describe the result, using simple words and an imperative verb such as `let`, `keep`, `restore`, `prevent`, or `reduce`.
- Name the concrete capability or corrected behavior. Avoid vague subjects such as `fix bugs`, `update logic`, or `improve handling`.
- Keep struct names, function names, file paths, algorithms, and implementation mechanisms out of the description. A scope may retain an established technical area name such as `providers` or `cli`.
- Keep the subject concise without losing its meaning. Do not impose an arbitrary length limit when the repository has none. Omit the final period.
- Describe only what the change supports. Do not promise faster performance, broader provider support, or new capabilities without evidence.

Examples of weak subjects and better alternatives, assuming the diff supports each result:

- Weak: `fix(search): fix category filter`
  Better: `fix(search): keep category filtering active when searching by product name`
- Weak: `perf(providers): narrow overpass bbox query`
  Better: `perf(providers): discover nearby stores faster when refreshing a location`
- Weak: `refactor(state): extract persistence helpers`
  Better: `refactor(state): make local state saving easier to maintain`

## Add details when useful

Separate the body from the subject with a blank line. Write the body as a bulleted list using `- `, with one point per item. Use the body for motivation, previous and new behavior, implementation details, compatibility notes, or relevant verification results. Keep it in English and avoid repeating the subject. Omit the body when the subject is enough.

For example:

```text
fix(cart): keep product thumbnails visible after changing search results

- Persist hydrated product image URLs on cart items instead of looking them up
  only from the latest search page.
- Add an integration test verifying thumbnails survive subsequent searches and
  page reloads.

Closes #12
```

Separate footers from preceding text with a blank line. Preserve required trailer syntax and include issue references (such as `Closes #12` or `Refs: #2`) or verification claims only when supported by the task and actual work. Use closing keywords only when the commit actually completes the referenced issue.

## Create the commit when requested

For a message-only request, return the message without changing Git state. When asked to commit, include only the intended files or hunks, review the final staged diff, and create the commit with the prepared message. Preserve unrelated work. Do not amend existing commits, rewrite history, or push unless authorized.

Before finishing, confirm that the message matches the committed diff and that the commit succeeded. Report the commit identifier and subject. If a hook fails, address failures within the task's scope and retry; do not bypass hooks or claim success while the commit is still blocked.
