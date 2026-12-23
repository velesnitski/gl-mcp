# ADR 095: Diagnose a job that cannot connect, and open the fix

## Status

Accepted (2026-12-23)

## Context

A deploy job that times out over SSH often fails only on some runners: each runner has
its own address, and a server's firewall may allow one and not another. Finding that out
by hand means reading several job logs. It is also easy to recommend a runner that
reaches the first server and is blocked at the next one.

## Decision

1. **`diagnose_job`** (read-only) reads the failed job and up to 40 recent job logs of
   the same project: the newest per job, runner and outcome, runs of the same job first.
   It builds a table of runner against server.
   - Connection errors come from SSH and Ansible output.
   - A connection counts as made on `changed`, a delegated `ok`, or gathered facts. A
     plain `ok` is ignored: local steps report it without connecting.
   - A refused login is not a network problem and is reported separately.
2. **Unknown is never treated as working.**
   - A tag is *proven* when every online runner with it reached every server, and a
     successful run of the job shows the full list of servers.
   - It is *likely* when at least one such runner did, none failed, and something is
     untested. The untested parts are listed.
   - Otherwise no tag is recommended, and the output says which access to ask for.
3. **It checks whether the problem is already solved:** a newer run with other tags, or
   current runners that have since connected.
4. **`fix_job_runner`** (write tool) repeats the diagnosis, so the tag always comes from
   evidence, and opens a merge request through the existing `commit_files` path.
   - Only a proven tag by default; `allow_untested` accepts a likely one, and the merge
     request lists what is untested.
   - Only the job's own `tags:` change, in a plain top-level block of `.gitlab-ci.yml`.
     Anything else is refused with the reason.
   - It never merges.

## Consequences

- Evidence stays within one project and about 300 recent jobs. A new runner starts as
  untested.
- Two runners on one machine are judged separately, so a tag may stay *likely* until
  both have run.
- An Ansible step that reports `changed` without connecting would count as a connection.
