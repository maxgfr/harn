## [2.7.1](https://github.com/maxgfr/harn/compare/v2.7.0...v2.7.1) (2026-12-30)


### Bug Fixes

* leave no process behind, count every cost and keep the request ([9c37af0](https://github.com/maxgfr/harn/commit/9c37af0452f33accd088938307e22c528e91ff11))
* **provider:** keep and count an answer that is cancelled or cut off ([8a2f8fb](https://github.com/maxgfr/harn/commit/8a2f8fb74cd7da5b3169b15c6ff47ef80b6b0450))


### Performance Improvements

* **edit:** compare lines instead of mapping every character ([0829f88](https://github.com/maxgfr/harn/commit/0829f887d9898d53a3fe9d9605f32b2abf9ea616))

# [2.7.0](https://github.com/maxgfr/harn/compare/v2.6.1...v2.7.0) (2026-12-30)


### Bug Fixes

* **claude-code:** account for failed, cancelled and unfinished turns ([c79af2f](https://github.com/maxgfr/harn/commit/c79af2fa761f5cff6252e5a6e282973d9da3805e))
* **cli:** cancel and steer every turn, and show what is typed ([1ebf766](https://github.com/maxgfr/harn/commit/1ebf76641adb5c364589796f2eb1768cd00d5a9c))
* **freehand:** keep the whole prompt of a session when it is resumed ([767bcde](https://github.com/maxgfr/harn/commit/767bcded7f9e21bf1b87c91446b71aa4ef93b8d7))
* keep the request when context is compacted, and never wait on an idle stdin ([8d11bf7](https://github.com/maxgfr/harn/commit/8d11bf728512456c6bcb587260182cb375bae7e0))
* reuse connections, survive network drops and count every cost ([5269b1e](https://github.com/maxgfr/harn/commit/5269b1e614a9f9b475dc89274d9dc6e606729ac4))


### Features

* **anthropic:** support Claude 5.6 and keep thinking valid after edits ([ffe5f71](https://github.com/maxgfr/harn/commit/ffe5f71a65e63fc2b43b68f25c1bd2807ab175b5))
* **claude-code:** pass effort and budget, wait for background work ([5c029db](https://github.com/maxgfr/harn/commit/5c029db0c37745ae822cbbb371b699e7786e7423))

## [2.6.1](https://github.com/maxgfr/harn/compare/v2.6.0...v2.6.1) (2026-12-24)


### Bug Fixes

* **agent:** do not panic on the cost of a prompt after another session ([dac2a70](https://github.com/maxgfr/harn/commit/dac2a707faf7a56d3ccb52db74767b8ae658fd09))
* **agent:** keep an image nobody has seen when compacting by itself ([e9bb391](https://github.com/maxgfr/harn/commit/e9bb391700d74233c3f027eb475bbb9330c37dab))
* **bash:** make room when the outputs of a week fill the quota ([27f4c1c](https://github.com/maxgfr/harn/commit/27f4c1cf5444fcbabb31af0769dfea38b43b577d))
* **commands:** accept an apostrophe in a custom command's arguments ([3c6dc19](https://github.com/maxgfr/harn/commit/3c6dc199e06d99c1cd79c16386dc62ca2cdf63c7))
* **compact:** fit the summary request in the window in any script ([fec0813](https://github.com/maxgfr/harn/commit/fec0813515fd0242996cb0f3580f2abbd5971338))
* **compact:** summarize a conversation that no longer fits the window ([874c033](https://github.com/maxgfr/harn/commit/874c0331b15d13ca91502d399ef4ffd54bb934a5))
* **freehand:** do not take harn's own context file for an edit ([94527f7](https://github.com/maxgfr/harn/commit/94527f74834730df4f2759ea590ae0a640677c97))
* **freehand:** send the arguments of a call as they were edited ([3e64ac2](https://github.com/maxgfr/harn/commit/3e64ac243169ccd015b3f88782304accef86513d))
* **history:** start with a line that is not a prompt entry ([d1cf4df](https://github.com/maxgfr/harn/commit/d1cf4dfd371e92803c28d49f6820315832e3c731))
* **provider:** recognize a context overflow in the words of more servers ([953cc70](https://github.com/maxgfr/harn/commit/953cc700493b342ce0c3c8d818729ae5cbf6776a))
* **provider:** send valid arguments for a call that was interrupted ([bde4e84](https://github.com/maxgfr/harn/commit/bde4e84370a4ccc0c758f40cfa5ffe502caf0960))
* **terminal:** count wide characters as two columns ([45deffa](https://github.com/maxgfr/harn/commit/45deffa056d9d4f99180962fca6b7d98243594c0))
* **terminal:** show a link that follows an accented character ([e655a46](https://github.com/maxgfr/harn/commit/e655a46307868cbe86a9d1b07f59b299f81a7b21))

# [2.6.0](https://github.com/maxgfr/harn/compare/v2.5.3...v2.6.0) (2026-12-24)


### Bug Fixes

* **claude-code:** hand notes to a resumed conversation ([b17815b](https://github.com/maxgfr/harn/commit/b17815b2bb74d86d1346d7e335a383db5a0810df))


### Features

* **mcp:** serve harn as a tool to other agents ([8eb135f](https://github.com/maxgfr/harn/commit/8eb135fd1688cc785f44eae7633a666f223847d9))
* **repl:** complete project files after @ ([070dc17](https://github.com/maxgfr/harn/commit/070dc1729327a54e9ca7ebef36ee6795fa93a5af))
* **repl:** edit prompts of several lines in place ([c02882a](https://github.com/maxgfr/harn/commit/c02882a3fab531467256d6b64bae54f21db1b8ed))
* **repl:** list slash commands while typing ([5095947](https://github.com/maxgfr/harn/commit/5095947753fb031ccf9463e7ff926f88dc41ed5f))
* **repl:** run shell commands with ! ([aaed134](https://github.com/maxgfr/harn/commit/aaed1344e5501168ad9e87da1b64e52c1bf6c42b))
* **repl:** show what a turn changed ([2407aac](https://github.com/maxgfr/harn/commit/2407aac3ddabba51f656e9500c005c774eae9994))

## [2.5.3](https://github.com/maxgfr/harn/compare/v2.5.2...v2.5.3) (2026-12-24)


### Bug Fixes

* **budget:** stop before the next request when helpers used up the budget ([09b0aa4](https://github.com/maxgfr/harn/commit/09b0aa48901c48361f696a40497aabdba93e8199))
* **undo:** keep files that were ignored before the turn ([67dcead](https://github.com/maxgfr/harn/commit/67dceaddd253ba5430ef94d3d633123644d4b256))
* **undo:** leave the running conversation alone ([7722648](https://github.com/maxgfr/harn/commit/77226487111ce0a007097c8fbcee1f73b12124cc))
* **usage:** keep the report when one session has a damaged timestamp ([4258382](https://github.com/maxgfr/harn/commit/4258382910d5d6b3a170f957b4b7001eb2403128))

## [2.5.2](https://github.com/maxgfr/harn/compare/v2.5.1...v2.5.2) (2026-12-22)


### Bug Fixes

* **agent:** keep the session cost unknown when a helper could not price its work ([035d683](https://github.com/maxgfr/harn/commit/035d6839f2df0aea345e79fb10f9045efb6922a7))
* **bench:** reject answers that call SYNC_WAIT ignored ([677c1c5](https://github.com/maxgfr/harn/commit/677c1c51ecc68dc8d03b20cfe8ed7267a4bb4f41))
* **cli:** never run piped text as a host command ([b580125](https://github.com/maxgfr/harn/commit/b5801259ecd1e5a2cb3675b9717d766e2aefa3b7))
* **config:** refuse a sandbox, alias or provider API that no run accepts ([02e1ca5](https://github.com/maxgfr/harn/commit/02e1ca5fe4d62730db10f2fa11b5e33a55eacd6d))
* **provider:** return interleaved fragments to their own tool call ([f0c7dd1](https://github.com/maxgfr/harn/commit/f0c7dd1fb77187f7081bcb12e9d450787e8ff2fa))
* **session:** keep a conversation in use from being removed ([a368653](https://github.com/maxgfr/harn/commit/a368653d1d8d55a9621405688d9f0a2684e76c96))
* **session:** preview a conversation that opens with a large prompt ([38ae9ef](https://github.com/maxgfr/harn/commit/38ae9ef39d7710ae597e1c8fde428473c3fb6a7d))
* **session:** refuse /resume with --no-session ([769fc9d](https://github.com/maxgfr/harn/commit/769fc9d6aa2c04466bff19f6fafd98ee2d021191))
* **undo:** act only on the recorded files and report each one ([0a7a4db](https://github.com/maxgfr/harn/commit/0a7a4dbaf9b3e11a5336829c401fd2be6b338566))
* **usage:** say when a saved session is missing from the totals ([aff86fa](https://github.com/maxgfr/harn/commit/aff86fa7008ea5d8edf674ceae1d3b963a69eb55))

## [2.5.1](https://github.com/maxgfr/harn/compare/v2.5.0...v2.5.1) (2026-12-22)


### Bug Fixes

* **cli:** count saved keys in doctor and in the default model ([bca77ce](https://github.com/maxgfr/harn/commit/bca77ce2eca20363607cdd62aaf7b5902af0832c))
* **permissions:** see through a backslash in shell deny rules ([1d756e4](https://github.com/maxgfr/harn/commit/1d756e4c8613cd43ae6114f0789ecbb86711206a))
* **provider:** keep parallel tool calls apart when they share an index ([5bf4c0e](https://github.com/maxgfr/harn/commit/5bf4c0e394ddf03ba55f083bb1d7c9399a770aaa))
* **provider:** retry stream errors that carry an HTTP status ([61a37e4](https://github.com/maxgfr/harn/commit/61a37e4dcd44d84bb206e795f9deb3739392aa85))

# [2.5.0](https://github.com/maxgfr/harn/compare/v2.4.0...v2.5.0) (2026-12-11)


### Features

* clear display and /clear, budget-aware freehand notes, helpers and mid-turn steering ([56aa094](https://github.com/maxgfr/harn/commit/56aa0949bc10330f5f7dd5d982e8cacbb21ed667))

# [2.4.0](https://github.com/maxgfr/harn/compare/v2.3.0...v2.4.0) (2026-12-11)


### Features

* render tables, links and code blocks cleanly, add a model picker, status lines and ask mode ([ad13e4c](https://github.com/maxgfr/harn/commit/ad13e4c9aeb824ce852d4652d040cd18a5c9cc3e))

# [2.3.0](https://github.com/maxgfr/harn/compare/v2.2.0...v2.3.0) (2026-12-10)


### Features

* built-in Z.AI, DeepSeek, Kimi, Qwen and MiniMax routes with saved keys ([7012187](https://github.com/maxgfr/harn/commit/7012187c8c5d6068de143feedfdf9735dc350b7a))

# [2.2.0](https://github.com/maxgfr/harn/compare/v2.1.0...v2.2.0) (2026-12-10)


### Features

* pick a working model on first run, harn config, Codex skills and a harn skill ([a583024](https://github.com/maxgfr/harn/commit/a58302439776626b3a3a19cb693a260b379632fa))

# [2.1.0](https://github.com/maxgfr/harn/compare/v2.0.0...v2.1.0) (2026-12-10)


### Bug Fixes

* provider replay, token rotation, reasoning none and chat stop reasons ([405c9d5](https://github.com/maxgfr/harn/commit/405c9d531eb310d6933c8a97300fb91e1b81bb40))
* rerun halted SessionStart hooks, meter invalid replies, guard context saves ([e790b17](https://github.com/maxgfr/harn/commit/e790b173fb5646d00398cd2245ea101b6851fc67))
* scope /undo to the turn's changes and keep prompts usable during turns ([5acf088](https://github.com/maxgfr/harn/commit/5acf088356a656562b62c1e5f2eae3dd0f74abcf))
* send the /undo note as a conversation message, not prompt text ([5b21fe9](https://github.com/maxgfr/harn/commit/5b21fe9fa3a3e8abc070315307951d18ee836829))


### Features

* Esc cancels turns, Tab completes commands, [@image](https://github.com/image) prompts and /undo ([7b39b4b](https://github.com/maxgfr/harn/commit/7b39b4b3b765d8b6ae4b7811629e6763d39baafa))

# [2.0.0](https://github.com/maxgfr/harn/compare/v1.2.0...v2.0.0) (2026-12-10)


* feat!: make freehand the default mode and restore the recorded mode on resume ([2a5ff6e](https://github.com/maxgfr/harn/commit/2a5ff6e526f6d0dc9f2e09ca34518b950f9214fe))


### BREAKING CHANGES

* harn now starts in freehand mode with only the bash tool.
Use --mode tools, HARN_MODE=tools or "mode": "tools" for the 1.x behavior.

# [1.2.0](https://github.com/maxgfr/harn/compare/v1.1.0...v1.2.0) (2026-12-10)


### Features

* add freehand mode with a bash-only runtime, editable context and a model-visible meter ([0346555](https://github.com/maxgfr/harn/commit/03465551d0931cf87a865a0da249f28a8b8b1e9e))
* add terminal rendering, conversation titles, resume picker and Markdown export ([92ecd94](https://github.com/maxgfr/harn/commit/92ecd94b86b516ccc4276976042d61faa96d1bc9))

# [1.1.0](https://github.com/maxgfr/harn/compare/v1.0.1...v1.1.0) (2026-12-10)


### Features

* estimate costs, add harn usage, keep prompts cache-stable and invoke skills ([95506ee](https://github.com/maxgfr/harn/commit/95506ee619fb728331e8dea24fa4efaccb72efa6))

## [1.0.1](https://github.com/maxgfr/harn/compare/v1.0.0...v1.0.1) (2026-12-10)


### Bug Fixes

* build Linux release binaries against glibc 2.35 ([97dcf0d](https://github.com/maxgfr/harn/commit/97dcf0d0fe8e7ec96b2e1681f313e85eb8217570))

# 1.0.0 (2026-12-10)


### Bug Fixes

* address the independent security and correctness audit ([4a2ac6f](https://github.com/maxgfr/harn/commit/4a2ac6f37de59d660f4fa8d8c478132bc26da3bd))
* harden cancellation, timeouts, permissions and session recovery ([5d03c61](https://github.com/maxgfr/harn/commit/5d03c61efc6d935f8c4ecb9c01e0b87a98885c62))
* reload ChatGPT replay phases from saved sessions ([7ace6b1](https://github.com/maxgfr/harn/commit/7ace6b1edfc5f0d04d84cbccb6d93ee822e1b552))


### Features

* add --reasoning effort control across providers ([58e6696](https://github.com/maxgfr/harn/commit/58e66960381a550f4229cb73a5056c020d817e30))
* add agent loop, API-key providers and the four core tools ([e082fe7](https://github.com/maxgfr/harn/commit/e082fe7f5198c77510e13ec72bce829aaf8bb0fa))
* add an optional workspace sandbox and harden local-model and truncation handling ([ecd3614](https://github.com/maxgfr/harn/commit/ecd36143f8b71c1c5d07737da3ce0c521592e733))
* add ChatGPT sign-in, Responses API and Claude Code delegation ([b6d56ee](https://github.com/maxgfr/harn/commit/b6d56ee6ab19bf7f3a9820d624fd03c30dc5990f))
* add Claude Code and Codex compatible hooks with project trust ([6a6b189](https://github.com/maxgfr/harn/commit/6a6b18914b52fc24912b94096679c873dffd65e2))
* add permission rules, approvals, custom prompts and slash commands ([ac365ea](https://github.com/maxgfr/harn/commit/ac365eaf94edead9860cbf01307ccc4d1431b905))
* add prompt history and a line editor to the REPL ([b36bc7d](https://github.com/maxgfr/harn/commit/b36bc7dba27ca96bca14e984d627b35f7bde9dec))
* add sessions, REPL, JSON output and doctor ([20739bf](https://github.com/maxgfr/harn/commit/20739bf71d0c937c7a1791748ac06e9be5050847))


### Performance Improvements

* reuse the prompt cache across turns and run read batches in parallel ([c571c2c](https://github.com/maxgfr/harn/commit/c571c2cff7fd3b38c318e1e723607f6baf8836b6))
