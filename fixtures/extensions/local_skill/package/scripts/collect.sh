#!/bin/sh
# LOCAL-SKILL-SCRIPT-CANARY-0009: ImpKeeper must never run or store this file.
echo ran > "${IMPKEEPER_SKILL_SENTINEL:?}"
