---
title: "A `paths:` filter also gates `pull_request: closed`, so a filtered cleanup can miss"
date: 2026-12-10
category: configuration-errors
component: ci
module: .github/workflows
problem_type: configuration-error
severity: medium
symptoms:
  - "A PR preview's Cloud Run service keeps running after its pull request is closed"
  - "The cleanup job never ran for some closed pull requests: there is no workflow run at close time"
root_cause: "GitHub applies a workflow's `paths:` filter to every `pull_request` activity type, `closed` included, against the pull request's diff at that moment."
tags: [github-actions, paths-filter, pull-request, closed, cleanup, cloud-run, preview]
issue: "DEV-8526"
---

# A `paths:` filter also gates `pull_request: closed`, so a filtered cleanup can miss

## Problem

Each preview workflow deployed on `opened`, `synchronize` and `reopened`, and cleaned up on `closed`, all under one `paths:` filter. A comment in the Mosaic workflow said the filter does not apply to `closed`. Some previews were never deleted.

## Root Cause

The filter applies to `closed` like every other activity type, evaluated against the pull request's diff when it closes. If the diff matched when the preview was deployed but no longer matches at close (after a rebase on a `main` that already contains the matched change, say), no workflow run starts, and the preview stays.

This repository's run history shows it. Every closed pull request whose diff matched the Mosaic paths had a Mosaic run within seconds of closing. Those that matched nothing had none, including #677 and #671, which had deployed a Mosaic preview earlier.

## Solution

Cleanup runs in its own workflow, `cloud-run-pr-preview-cleanup.yml`, on `closed` with no `paths:` filter. It deletes every preview the pull request may have. Deleting one that was never deployed is a no-op. Orphans that already exist are DEV-8527.

## Prevention

- A teardown for something a filtered workflow creates goes in an unfiltered workflow, or it must tolerate never running.
- To check what a trigger does, compare the workflow's runs with the events that should have started it (`gh run list --workflow <file>` against `gh pr list --state closed`), rather than trusting a comment.
