#!/usr/bin/env bash
# Whether ACTOR may release (S5.2, Q6 of design/tracks/ci-cd-redesign.md): an admin or a maintainer.
# Write access is enough to dispatch a workflow, so release-cut.yml asks this itself.
#
#   env: GH_TOKEN GH_REPO ACTOR
set -euo pipefail
: "${GH_REPO:?}" "${ACTOR:?}"
role="$(gh api "repos/$GH_REPO/collaborators/$ACTOR/permission" --jq .role_name)" || role=unknown
case "$role" in
  admin | maintain) echo "$ACTOR is $role." ;;
  *) echo "::error::Only a maintainer may release; $ACTOR has the role '$role'."; exit 1 ;;
esac
