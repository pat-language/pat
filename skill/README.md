# Agent skill for pat

`skill/pat/` is an [Agent Skill](https://agentskills.io) that teaches a
coding agent to write pat: `SKILL.md` (the entry point, with its
`name`/`description` frontmatter and the build-and-check workflow),
`guide.md` (pat for Python and Rust programmers, meant to be read in
full) and `examples/` (idiomatic programs with their input and exact
output). To install it for Claude Code, copy the folder into your skills
directory, `cp -r skill/pat ~/.claude/skills/pat` for every project or
`.claude/skills/pat` inside one project; other agents that read Agent
Skills take the same folder in their own skills directory. The skill is
maintained with the language and states the pat version it was checked
against (v0.7.4); `tools/check_skill.sh` builds every example and every
program of the guide with the installed pat and compares their output.
