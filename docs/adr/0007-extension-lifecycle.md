# Separate extension installation, activation and execution

A project needs to reproduce its extension versions without copying the owner's permissions. Installation records package identity and integrity without running its code; activation makes it available in a selected scope, and every invocation remains subject to current runtime policy. This adds a review step but prevents an imported skill, update or lockfile from silently granting authority.
