#!/usr/bin/env bash
LINE_CEILING=500
NEAR_CEILING=450
ATOMIC_FILE_LIMIT=5

BOARD_NUMBER=8
BOARD_OWNER="julioCoronetti"
PROJECT_ID="PVT_kwHOC8mDy84Blf4U"
STATUS_FIELD_ID="PVTSSF_lAHOC8mDy84Blf4UzhkMioY"
DONE_OPTION_ID="98236657"

HOOK_SCRIPTS=(
  session_start.sh
  pre_tool_use.sh
  post_tool_use.sh
  stop_cleanup.sh
)

COMMIT_HEADER_REGEX="^(feat|fix|refactor|test|docs|chore|perf)\((config|protocol|transport|engine|session|cli|ui/app|ui/cache|ui/editor|ui/markdown|ui/modal|ui/tab|ui/viewport|tests|agents|wiki|audit)\): .{1,72}$"
