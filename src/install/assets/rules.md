# Yaadgaar task ledger and memory

<!--
  This file is written by `yaadgaar install` and REPLACED WHOLE on every run.
  yaadgaar owns it outright: anything added here by hand is lost on the next
  install. Put your own instructions in CLAUDE.md, which yaadgaar only ever
  writes one line into (D76).
-->

The `yaadgaar` MCP server is available in this session. Its tools appear as
`mcp__yaadgaar__*`. It holds this project's task list and memories on the yadgarhq gateway.
Use it to record work that the next session must be able to find.

**Up to three task systems can be live in one session. They are separate.**

- `mcp__yaadgaar__*` (this server): this project's shared task ledger on the
  yadgarhq gateway. Use it for work that must outlive this session. The rest
  of this file is about these tools only.
- `TaskCreate`, `TaskList` and the other Claude Code task tools: a checklist
  for this session only. Use them to track the steps of the work in hand. They
  are not kept after the session ends.
- `mcp__yadgar__task_*`, if present: a different product, the yadgar memory
  engine, with its own task list and its own rules. Its tools require a
  `project_id` argument; `project` there is only an optional override. Follow
  that server's own instructions for its tools. Nothing in this file applies to
  them.

Do not file the same task in both ledgers. Do not copy tasks from one ledger to
the other unless the person asks. If both ledgers are present and CLAUDE.md,
or a file it imports, does not say which to use for deferred work, ask the
person once. If you cannot ask (unattended run), follow whichever loaded
instructions name a ledger.

**For `mcp__yaadgaar__*` tools, the project is chosen for you.** The client
names the project once, from the directory the session was started in. It
uses the first source that names one:

1. the first `.yadgar/project-id` file found walking up from the directory;
2. the repository's `origin` remote, as `<owner>/<repo>`;
3. for a folder with neither, the local map that `yaadgaar project create`
   writes, as `local/<folder name>`.

You do not pass a project to these tools. The project does not follow a `cd`
during the session; to work on another project, start a new session there. If
a call is refused because no project was sent, tell the person to run
`yaadgaar project create` in that directory.

**A repository or folder with no project.** If a call is refused because the
gateway registers no project for this workspace, tell the person to run
`yaadgaar project create` in it, then start a new session. That command
creates the caller's own project, named from the repository's `origin` or,
in a plain folder, `local/<folder name>`; a repeat returns the same project.
No tool creates a project, so a project is never created automatically.

**The tools.** The descriptions and argument schemas in the server's tool list
are the authority; read them. Today the tools are task tools, one project
tool, memory tools, wiki tools, block tools, agent-prompt tools and adr tools, named here without the
`mcp__yaadgaar__` prefix. The task tools come first:

- `find_tasks` lists the project's tasks, oldest first (by `id`, a UUIDv7),
  one page at a time. To get only some statuses, pass `statuses`, for example
  `["in_progress", "open", "blocked"]`; omit it to get every status. Pass
  `fields: "summary"` to get only `id`, `number`, `title`, `status` and
  `version` for each task, with no body. Pass `fields: "index"` to get only
  `number`, `status` and `title`; a row from another project also carries
  `project_id`. Use `index` to scan a list, then read the one task you need
  for its `version`. When the answer carries a
  `next_page_token`, pass it as `page_token` to get the next page.
- `read_task` reads one task in full, by its `id` or its per-project `number`.
  The answer carries the task's current version.
- `create_task` files a new task. Give it a `title` of at most 128 code
  points, and a `body` that someone can act on without this conversation. To record the task's reference in
  another tracker, pass `legacy_ref`. Make it URN-shaped, for example
  `urn:yadgar:ledger:<project>:<id>`. The gateway stores it as given and
  returns it in `links`; it does not check the shape. To make a retry safe,
  pass your own `idempotency_key`. The same key with the same arguments
  returns the first call's task. The same key with different arguments is
  refused. Keys compare case-insensitively. A replay returns the first call's
  version, which can be stale: read the task again before you edit it.
- `edit_task` changes a task's title or body. Send the `id` (or the `number`)
  and the version you last read as `expect_version`. It never changes the status. A title has at
  most 128 code points; a longer title is refused. To detect a body that was
  cut off in transit, send `expect_body_sha256` with the new `body`: the
  SHA-256 of that body as 64 lowercase hex characters. The gateway refuses the
  edit when the digest does not match.
  To change part of a body, send `patch: {old, new, expect_count}` instead of
  `body`; never send both. It is a literal replace of every occurrence of
  `old` by `new`, with no regex. An empty `new` deletes. The edit is refused
  unless `old` occurs exactly `expect_count` times. `old` and `new` are each
  at most 64 KiB, and the resulting body is at most 1 MiB. With `patch`,
  `expect_body_sha256` is the hash of the body before the edit, as you read
  it. To detect a `new` that was cut off in transit, send
  `patch.expect_new_sha256`, the SHA-256 of `new` as 64 lowercase hex
  characters. It must sit inside `patch`; it is refused at top level.
- `transition_task` moves a task to another status: `open`, `in_progress`,
  `blocked`, `done`, or `dropped`. Send that status as `to`. It also takes
  `expect_version`, and the `id` or the `number` of the task. The answer
  carries `from`, the status the task had before the move. `unspecified`
  means the prior status is unknown.
- `edit_task` and `transition_task` take no idempotency key. The gateway uses
  a fresh key for each call, so a retry is a new request, not a replay. After
  a call with no answer, read the task again before you retry.
- `read_task`, `edit_task` and `transition_task` each take either the `id` or
  the `number` of the task, never both. A `number` is the task's number in the
  caller's own project.
- Every task answer carries `project_id`, the name of a project. In a
  `read_task` answer it is the project the task is in. In a `find_tasks`
  answer it is the project listed, once per answer. In a `create_task`,
  `edit_task` or `transition_task` answer it is the project written to. Read
  it to confirm which project a call used.
- `list_projects` lists the projects the caller can use.

**When a call is refused, read the message.** A refusal a program can act on
starts with a reason token and a colon: `VERSION_MISMATCH`,
`PATCH_COUNT_MISMATCH`, `PATCH_RESULT_TOO_LARGE`, `BODY_SHA256_MISMATCH` or
`PATCH_NEW_SHA256_MISMATCH`. On `VERSION_MISMATCH` the version of the task or
memory changed after you read it: read it again and retry once with the new
version.
`transition_task` can also return `VERSION_MISMATCH`, as `edit_task` does. The
memory edit and remove tools return it too.
A memory call that carries a secret is refused with `SECRET_DETECTED`, or with
`SECRET_SCAN_INCOMPLETE` when the scan cannot finish. Nothing is stored. Take the
secret out of the call, or tell the person. Do not resend the same call.
For any other refusal — a move the task's status does not allow, an edit with
neither a title nor a body, a status that does not exist — do not retry the
same call. Fix the request, or tell the person.

**Keep the list true.** File a task for work you find but do not do now. Move a
task when its state changes, not at the end of the session. A task that nobody
files or advances is invisible to the next session.

**The memory tools.** They hold working facts and gotchas that a later session
needs. Each tool has one job:

- `read_memory` reads one memory by `id`, or many by `ids`.
- `find_memories` lists the memories you can see, oldest first, one page at a
  time. It takes only `page_size` and `page_token`. Rows carry no content: read
  a memory by id for its content.
- `edit_memory` changes a memory. It needs `id` and `expect_version`.
- `remove_memory` removes a memory. It needs `id` and `expect_version`. Only the owner
  can remove a memory, and the removal is soft.
- The tool that stores a new memory is named in the capture-routing list below.

These names are the only memory tools. There is no tool named after the words
"memorize" or "forget".

**Queued writes and notices.** On a gateway with a queue, `create_memory`
stores nothing before it answers. It answers
`{"queued":true,"job_id","idempotency_key"}`: the job id and the key the write
was queued under. The memory has no id yet. A gateway with no queue stores the
memory first and answers with its id. The tool description says which one you
have.

Where the gateway offers the wiki, the page create tool always queues. It
answers `{"queued":true,"job_id","idempotency_key"}`, as a queued memory
create does, and adds `warnings` when the module sends any, such as for a page
over 65,536 bytes. The page has no id or version yet. On a gateway with a
queue, a failed queued page create arrives later as a `notice`, as a memory
create's does.

A queued write that the module refuses, or gives up on, comes back later as a
`notice` item on a later tool answer in the same project. Each notice is one
text item appended to `content`, at most five per answer; a project-resolution
note can follow them. The item reads
`notice <reason>: <summary> (key <key>) — <detail>`. The answer's
`_meta["io.yadgarhq/notices"]` lists the same notices with `id`, `reason`,
`summary`, `detail`, `idempotency_key`, `stage`, `collapsed_count` and, when the
module names a record, `target_urn`. The `idempotency_key` of a notice is the
key of the write it names. The `reason` is a gRPC code name or `GAVE_UP`.
`collapsed_count` is the number of refusals the notice stands for. Above 1, the
notice names only the first write's key; the other folded writes are not named.

A notice is shown once and is not repeated. If the answer is lost, the notice
is lost. Act on it in the turn it appears. A notice can concern a write that
another session of this install made, or, after a short window, any session of
yours in this project: do not assume the write was yours.

For a notice whose `reason` is `GAVE_UP`, send the same arguments again under
the same key: if an earlier attempt was applied, the write replays and nothing
is stored twice. For any other `reason`, nothing was stored: fix the content and
create it again under a new key; if you cannot fix it, tell the person. A
`DIFFERENT_REQUEST` refusal means a different payload holds the key until its
claim expires, so use a new key for the new request. If the notice or answer
names a `target_urn`, read the target by it. Use the same key also to repeat a write whose
answer you did not receive. The same-key rule above covers a queued page
create too.

**The wiki tools.** A wiki page is curated, durable knowledge: a convention, a
runbook, or how a mechanism works. The six wiki tools are optional: a gateway
with no wiki module does not list them, and a call of one is refused. The
wiki tools are optional until every deployment serves them. Use a wiki tool
only when `tools/list` shows it. Each tool has one job:

- `create_wiki_page` creates a page in this project. It needs `title` and
  `content`. It always queues, as the paragraph above says.
- `read_wiki_page` reads pages by `id`, or many by `ids`. A read returns the
  whole body of a page; give `version` to read an older version.
  Give `anchor` from a search hit, with `id`, to read only that section of the
  current version; not with `version` or `ids`. Gateway version 0.24.35 is the
  first to serve `anchor`.
- `find_wiki_pages` lists the pages you can see, oldest first, one page at a
  time. Rows carry no content: read a page by id for its content.
- `find_wiki_page_versions` lists the past versions of one page, by its `id`, newest first.
- `edit_wiki_page` changes a wiki page. It needs `id` and `expect_version`. To change
  part of the body, send `patch`: `patch` is a literal replace of every
  occurrence of `old` by `new`, refused unless `old` occurs exactly
  `expect_count` times. Send `patch` or `content`, never both.
- `remove_wiki_page` removes a page. It needs `id` and `expect_version`. Only the owner
  can remove a page, and the removal is soft.

A wiki edit that writes tags resolves each tag and answers its status: an
unknown tag comes back PROPOSED. The queued page create answers no tag status.
On `VERSION_MISMATCH`, read the page again and retry once with the new version.

**Wiki privacy.** In a project of an organisation, a new wiki page is readable
by every team with access to the project unless you pass `visibility: "private"`.
In any other project it is PRIVATE. Mark personal or preference wiki pages
PRIVATE. A wiki write that carries a secret is refused with `SECRET_DETECTED`,
or with `SECRET_SCAN_INCOMPLETE` when the scan cannot finish. Nothing is
written. Take the secret out of the call, or tell the person. Do not resend
the same call.

**The block tools.** A block is a named piece of context, such as a standing
instruction, that this client loads for you. Each tool has one job:

- `create_block` creates a block in this project. It needs `name` and `content`. It is yours.
- `read_blocks` reads the resolved set for this project, each block whole:
  SYSTEM first, then ORG, TEAM and USER. It takes no arguments.
- `find_blocks` lists your own blocks in every project and marks the shadowed
  ones (a higher level holds the name). It also lists the TEAM, ORG and SYSTEM
  blocks you can see. Rows carry no content.
- `edit_block` replaces the whole content of a block, or its byte cap; there is
  no partial edit. It needs `id` and `expect_version`.
- `remove_block` removes a block. It needs `id` and `expect_version`.

A block is injected at the start of every session, after the task list. A
block is at most its byte cap. A block over its byte cap, or over the
project's budget (`BLOCK_BUDGET`), is refused, not truncated. The session-start
section has a fixed share of the context. When it is cut, it ends with the line
`(cut at 2,000 bytes; call read_blocks for every block)`: then call the read
tool above for every block.

**The agent-prompt tools.** An agent prompt is a named text that you reuse.
A `pattern` is a dispatch prompt. A `discipline` is a rule that a pattern
composes. The seven agent-prompt tools are optional: a gateway with no
agent-prompt service does not list them, and a call of one is the
unknown-tool error. Use them only when `tools/list` shows them. Each tool has
one job:

- `create_agent_prompt` creates a prompt. Give `kind` (`pattern` or
  `discipline`), `name`, `purpose` and `content`. A pattern can name the
  disciplines it composes in `composes`. The prompt is yours, a user prompt.
  An optional `idempotency_key` makes a retry safe. The answer carries `id`,
  `version` and `level`.
- `read_agent_prompt` reads one prompt whole. Give `id` (with an optional
  `version`), or give `name` (with `kind`, a pattern when you give no `kind`).
  The answer carries `content`, `level`, `version` and `content_sha256`.
  With or without a `kind`, a read by name returns the first prompt of that
  kind, of the system, org, team and the user's own, that holds the name.
- `find_agent_prompts` lists the prompts you can see, of one `kind` or of
  every kind, optionally by `name_prefix`, one page at a time. Rows carry no
  content. A row carries `shadowed`: true on a user prompt whose name a system or org
  prompt, or a prompt of one of your teams, holds.
- `find_agent_prompt_versions` lists the past versions of one prompt by `id`,
  newest first. Rows carry no content. To read an old version, give its `id`
  and `version` to the read tool.
- `edit_agent_prompt` changes a prompt you own. Give `id`, `expect_version`
  and at least one of `purpose`, `content` and `composes`. `content` replaces
  the whole content. The kind and the name cannot change.
- `remove_agent_prompt` removes a prompt you own. It needs `id` and
  `expect_version`.
- `compose_agent_prelude` composes the prelude for a dispatch. Give `pattern`
  and, as an option, a short task topic. It returns the whole pattern: the
  contract, the disciplines the pattern composes, then the pattern, resolved
  for you. Put the prelude before your dispatch prompt.

The prelude is the first text item, `content[0]`, or `structuredContent.text`.
Never join all the text items. Later text items can be notices or a
project-claim resolution note. They are not part of the prelude.

An unknown pattern is an error, never a licence for a bespoke prompt. The
refusal starts with `UNRESOLVED_NAME:`. A discipline that the pattern composes
and that has no prompt is refused with `UNRESOLVED_DISCIPLINE:`. A name that
two of your teams define is refused with `AMBIGUOUS_LEVEL:`: read one team's
prompt by its `id`. The compose tool cannot choose a team: after
`AMBIGUOUS_LEVEL:` from it, tell the person. After any of these, do not write a dispatch prompt of your
own in its place. List the prompts to find the right name, or tell the person.

Only user-level prompts are written through these tools. System prompts change
only with a new chart version. Org and team prompts change only through the
organisation's Argo CD values. A seeded prompt cannot be edited or removed.
The refusal can start with `SEEDED_READ_ONLY:`, or it can be a plain refusal. A user prompt whose name a
system, org or team prompt holds is listed as shadowed and is never used.
If an edit or a remove is refused because the version moved, the refusal can
start with `VERSION_MISMATCH:`. Read the prompt again and retry once with the
new version.

**The adr tools.** An ADR is a durable decision record. The five adr tools are
optional: a gateway with no adr module does not list them, and a call of one
is the unknown-tool error. Use them only when `tools/list` shows them. The adr
tools refuse every create until the estate cutover. Until then, the memory
engine's `adr_add` stays the write path for ADRs: write a new ADR with it, not
with the create tool below. `adr_add` is a tool of the yadgar memory engine,
not of this server. Each adr tool has one job:

- `create_adr` creates an ADR in this project. It needs `title`, `status`,
  `decided_on`, `context`, `decision`, `rationale`, `consequences` and
  `revisit_trigger`. Until the estate cutover it is refused.
- `read_adr` reads one ADR whole, by its `id` or its per-project `number`.
- `find_adrs` lists the ADRs you can read in this project, as rows with no
  prose, one page at a time. With no `statuses`, it lists the proposed and
  accepted ADRs.
- `edit_adr` changes a proposed ADR that you own. It needs `expect_version`, and the
  `id` or the `number` of the ADR.
- `transition_adr` moves a proposed ADR that you own to accepted or rejected.
  Send that status as `to`. It needs `expect_version`, and the `id` or the
  `number` of the ADR.

**The recall tool.** `recall` returns ranked passages from the memories you
can read, and from wiki pages where the wiki is registered, for one query.
Give exactly one of `query` and `handle`. A `query` answers a compact form: a
`handle`, and results that each hold `n`, a snippet and tags. A `handle` from a
recall answer expands it: call recall again with that `handle` and no `query`.
The full form holds each result's content, tags, score, provider and urn. A
record's other fields need its own read tool. `limit` and `tags` go with
`query` only. A handle lives one hour unless the deployment set less. A handle
that is expired, evicted or not yours is refused: run the query again. An
answer can carry `degraded`. `degraded` names a provider that did not answer,
so the passages can miss that provider's records. An answer with
`reranked: false` is in each provider's own order. An answer with `no_handle`
kept no handle: `too_large` or `cache_unavailable`. Recall is optional, and
gateway version 0.24.34 is the first to serve it: a gateway with no recall
module does not list it, and a call of it is the unknown-tool error. Use it
only when `tools/list` shows it.

**Capture routing.** The words "memorize", "remember", "record" and "forget"
mean "put this where it belongs". Pick the destination by the kind of content:

- a durable decision goes to the ADR tool create_adr after the estate
  cutover, and to the memory engine's `adr_add` until then;
- structure, conventions and how a mechanism works go to the wiki tools;
- a working fact or gotcha goes to `create_memory`, which needs `content`;
- a reusable dispatch prompt goes to the agent-prompt tools;
- deferred work goes to `create_task`;
- forget goes to the matching remove tool, for example the one for
  memories above.

A tool that the gateway does not serve yet is named here in words, not in
backticks. Use it only when `tools/list` shows it.

**The `yask` trigger word.** When the user's message starts with `yask`, treat
the rest of the message as a question to answer from yadgar. Call the ask tool
when the gateway offers it. Otherwise call recall (and the wiki and ADR reads
where relevant), then answer and cite the sources you used. `yask` is a word
for the user to type. It is not a tool name.

**Tags and privacy.** A new tag name on a PRIVATE or TEAM memory becomes a
PROPOSED tag that administrators see. They never see the memory. A queued create
answers no tag status; an edit that writes tags answers each tag's status. Mark personal
or preference memories PRIVATE. Pass `visibility: "private"` when you create the
memory; an edit cannot change it.

This file describes the task, project, memory, wiki, block and agent-prompt tools of
gateway version 0.23.2, the adr tools of gateway version 0.24.10, and the `project_id` on task answers of gateway version 0.24.29. The wiki and adr tools are optional on the gateway. A newer gateway can serve more; its tool list is the authority.
