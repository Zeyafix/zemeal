---
name: ze-pr
description: Draft, review, create, and update pull requests with plain English outcome-focused titles, a consistent body, honest testing results, and before/after evidence for visual changes. Use when preparing a PR title or description, opening a PR, or updating its presentation.
---

# Ze PR

Write every PR title, body section, media label, and generation credit in English. Explain the change to a reader who has not seen the conversation or diff.

## Understand the PR

- Read `AGENTS.md` and any applicable repository instructions, then inspect the complete diff against the intended base branch (`main` by default). The final diff is the source of truth for the title and body.
- Identify the user's problem, the solution, and the resulting behavior. For maintenance or documentation, explain the benefit to developers or agents without inventing an application feature.
- Check related GitHub issues (ZeMeal follows Issues Driven Development) so the PR links accurate issue numbers and uses closing keywords only for issues the PR actually completes.
- Gather the checks actually performed and determine whether the diff changes the visible UI (for example the local browser UI in `zemeal serve`, including desktop/mobile layout, map interactions, motion, or other behavior over time).
- When the scope changes, rewrite the title and body around the final implementation. Leave out abandoned approaches and conversational history unless they explain a relevant tradeoff.

## Write the title

Use `type(scope): plain English outcome`. Choose a conventional type such as `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `build`, `ci`, or `chore` that matches the change. Use a short scope when it helps (for example `cart`, `search`, `map`, `ui`, `cli`, `providers`, `share`, `state`, or `skills`); omit it otherwise. Preserve the repository's applicable title conventions.

Write a simple, human-readable description of what becomes possible, what gets fixed, or what becomes easier. Use an imperative verb such as `let`, `keep`, `restore`, or `prevent`. Keep implementation details, struct and function names, file paths, and algorithms out of the description; an established technical area name may remain in the scope. Omit the final period.

Examples, assuming the diff supports the stated outcome:

- Weak: `feat(map): implement radius slider overlay`
  Better: `feat(map): let users adjust the search radius directly on the map`
- Weak: `fix(search): fix category filter`
  Better: `fix(search): keep category filtering active when searching by product name`
- Weak: `docs(skills): add PR instructions`
  Better: `docs(skills): help agents explain what a PR changes for users`

## Write the body

Use the following sections in this exact order. Begin the body with `## Summary`; place no introduction above it. Include `## UI Changes` only for visual changes. Always include `## Changes` and `## Testing`, then finish with the generation credit.

### Summary

In a short paragraph, explain the user's problem first, then the solution and resulting behavior. Use simple words, name the affected user or task, and describe only outcomes supported by the diff. Reference related GitHub issues (for example `Closes #12` or `Related to #2`) when supported by the diff. Keep implementation details in `Changes` when they help reviewers.

Hypothetical ZeMeal example:

> Product thumbnails vanished from the cart as soon as users ran another search, making it harder to scan saved items before shopping. Cart items now persist their hydrated image URLs in local state, so thumbnails stay visible across searches and page reloads. Closes #12.

### UI Changes (conditional)

Include this section only when the PR changes the visible UI. Match the evidence to the change:

- Static visual changes: include exactly one image before the change and one image after it.
- Dynamic visual changes, such as map gestures, slider feedback, animations, or transitions: include exactly one short video before the change and one short video after it. Each video's actual encoded resolution must be **1920 x 1080 pixels**, and all relevant text must be readable during playback. Verify the saved videos; setting a browser viewport alone does not establish the recording resolution. Use framing and scale that keep text legible; enlarging an unreadable recording is insufficient.
- If the PR contains both distinct static and dynamic visual changes, include both pairs.

Label each item `Before` or `After` and briefly identify the demonstrated change. Use the same representative data (for example an isolated state file in `temp/`), scenario, viewport, theme, and framing within each pair so the comparison is meaningful. For videos, show the same short interaction from start to finish.

Capture real behavior from the PR's base and final versions. Capture the baseline before editing when practical; otherwise use an isolated checkout without disturbing the developer's work or state. Do not fabricate screenshots, recordings, or claims about observed behavior.

Keep all temporary PR images, videos, intermediate captures, converted files, and temporary body files inside the gitignored `temp/` directory (for example `temp/pr/`), following `AGENTS.md`. Never commit or force-add media to Git, a tracked repository asset directory, or another repository branch. Upload the final media as GitHub PR attachments or to an authorized external artifact service, and reference the hosted media in the body. Local filesystem paths are not usable PR attachments.

If capture or upload is unavailable, finish the reviewable text and report the specific missing evidence. Do not publish a visual PR with fabricated evidence, broken links, or media placeholders; resume publication once the required media is available.

#### Upload media with GitHub CLI

Check `gh pr create --help` or `gh pr edit --help` for `--attach` before choosing a browser upload or asking the developer to sign in. When supported, prefer `gh` to upload images and videos using its existing authentication.

Keep the temporary body file and media inside `temp/pr/`. Reference the files in their intended positions in the body, for example `![Before: map without radius slider](./before.png)` and `![After: radius slider overlay on map](./after.png)`, then pass both files:

```bash
gh pr create --base main --head <branch> --title "<title>" --body-file temp/pr/body.md --attach temp/pr/before.png --attach temp/pr/after.png
gh pr edit <number> --body-file temp/pr/body.md --attach temp/pr/before.mp4 --attach temp/pr/after.mp4
```

Paths referenced in `--body-file` are relative to that file's directory, with the working directory as fallback. `gh` rewrites matching references to hosted attachment URLs; unreferenced attachments are appended. Image alt text can also follow the attachment path after `#`; videos have no alt text. The video resolution and readability requirements above still apply.

A partial attachment failure can return a nonzero exit code after the PR has already been created or updated. Read its reported URL and current body before retrying; check for an existing PR by head branch before repeating creation. Repair missing media on the existing PR and verify the hosted files and rendered body. Use a browser or another authorized upload route if the installed CLI lacks attachment support or its upload cannot complete.

### Changes

Use a bulleted list of concrete changes. Start each bullet with an imperative verb, such as `Save`, `Restore`, `Persist`, or `Preserve`. Include implementation details only when they help a reviewer assess the change. Do not repeat the summary or list every edited file.

Hypothetical ZeMeal example:

```markdown
- Persist hydrated product thumbnail URLs on cart items in local state.
- Reuse saved thumbnail URLs when rendering the cart across subsequent searches.
- Cover thumbnail persistence and reload rendering with an integration test.
```

### Testing

Describe all checks actually performed before creating the PR, including automated checks, builds, manual scenarios, and media inspection when applicable. Give the command or procedure, its result, and the relevant platform or viewport. Distinguish passing checks from failures and blocked checks. Never imply a check passed merely because it was planned or a test file exists.

Record relevant checks that were not run and explain why. If no checks were run, say so and give the reason. Report only completed CI results as completed; label pending CI explicitly. Keep results aligned with the final code and rerun affected checks after further changes when needed.

For ZeMeal behavior changes, account for the applicable project requirements from `AGENTS.md` and the repository toolchain:

- **Reversible actions**: every add, set, check, or attach action has a working inverse (remove, clear, uncheck, detach, or undo).
- **Human and agent parity**: humans and AI agents perform the same actions through the same CLI and web interfaces.
- **Single source of truth**: CLI, local browser UI (`zemeal serve`), and persisted state use the same authoritative dataset.
- **Temporary files**: temporary files and local state remain inside `temp/` and untracked by Git.
- **Build, lint, and UI checks**: report which Rust checks ran (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, which also enforce `build.rs` source policy rules). For browser UI changes, state which viewports (such as desktop and mobile) were actually verified; do not claim responsive parity from a single-viewport check.

State what was verified and any remaining gaps.

### Generation credit

Finish the body with one plain sentence identifying the actual model, application, and harness that generated the PR. Use the current runtime's supplied identity or authoritative configuration; do not copy the example as a fixed signature or guess missing details. When a detail is unavailable, state that it is unavailable in the credit.

Example for the matching runtime only:

```text
Generated by GPT-6.1 Sol in T3 Code using the Codex harness.
```

## Create or update the PR when requested

For a title or body request, return the requested text without changing remote state. When asked to create or update a PR, confirm the repository, base branch, head branch, and existing PR from available context, then use the prepared title, body, and required media. The skill itself does not authorize unrelated commits, pushes, merges, or external uploads.

Use structured tool arguments for multiline bodies when available. With `gh`, write the exact body to a temporary file inside `temp/` (for example `temp/pr/body.md`) and pass it with `--body-file` so Markdown and newlines are preserved.

When T3 Code provides PR tools, prefer them for standard PR operations when they support the required action (`pull_request_create` links the PR automatically). Whenever a PR is created, taken over, or updated with media via `gh` or another host tool, register it immediately with `link_pull_request` (or `link_pull_requests` for multiple PRs).

Read back the resulting PR and verify the title, section order, issue references, rendered media, testing claims, and final credit. Report its URL and any unresolved limitation. If publication fails, preserve the prepared text and media in `temp/pr/`, report the failure, and avoid creating duplicate PRs when retrying.
