//! Visible-install, scope-rule and install read projection for the WP09
//! extension registry. Reads are keyed by the calling project: only its own
//! project installs and global installs are visible, ordered by install order,
//! and scope rules are projected with deterministic ordering.

use std::collections::BTreeMap;

use impkeeper_extensions::{
    ActivationState, ExtensionType, InstallScope, InstallState, OriginKind, ScopeKind, ScopeRef,
    ScopeRule, compute_permission_digest, parse_manifest,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::StorageError;

use super::{ExtensionInstallRecord, ExtensionKey, ext_error, payload_error, project_key};

pub(crate) struct InstallRow {
    pub(crate) install_seq: i64,
    pub(crate) record: ExtensionInstallRecord,
    pub(crate) instruction_bytes: usize,
}

pub(super) const INSTALL_SELECT: &str =
    "SELECT install_seq, install_scope, project_id, extension_id, version,
        extension_type, integrity_digest, permission_digest, origin_kind, state, manifest_json,
        file_count, installed_by, installed_at, length(CAST(instruction_body AS BLOB))
     FROM extension_installs";

type RawInstall = (
    i64,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    String,
    i64,
    i64,
);

pub(super) fn raw_install(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawInstall> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
        row.get(12)?,
        row.get(13)?,
        row.get(14)?,
    ))
}

pub(super) fn decode_install(raw: RawInstall) -> Result<InstallRow, StorageError> {
    let (
        install_seq,
        scope_label,
        project_id,
        extension_id,
        version,
        type_label,
        integrity_digest,
        permission_digest,
        origin_label,
        state_label,
        manifest_json,
        file_count,
        installed_by,
        installed_at,
        instruction_bytes,
    ) = raw;
    let install_scope = InstallScope::from_label(&scope_label).ok_or_else(payload_error)?;
    let manifest = parse_manifest(&manifest_json).map_err(|_| payload_error())?;
    let extension_type = ExtensionType::from_label(&type_label).ok_or_else(payload_error)?;
    let origin = OriginKind::from_label(&origin_label).ok_or_else(payload_error)?;
    let state = InstallState::from_label(&state_label).ok_or_else(payload_error)?;
    if manifest.id != extension_id
        || manifest.version.to_string() != version
        || manifest.extension_type != extension_type
        || manifest.origin != origin
        || compute_permission_digest(&manifest) != permission_digest
        || (install_scope == InstallScope::Global) != project_id.is_empty()
    {
        return Err(payload_error());
    }
    Ok(InstallRow {
        install_seq,
        instruction_bytes: usize::try_from(instruction_bytes).map_err(|_| payload_error())?,
        record: ExtensionInstallRecord {
            install_scope,
            project_id,
            extension_id,
            version,
            extension_type,
            integrity_digest,
            permission_digest,
            origin,
            state,
            file_count: u32::try_from(file_count).map_err(|_| payload_error())?,
            installed_by,
            installed_at,
            manifest,
        },
    })
}

pub(crate) fn load_install(
    conn: &Connection,
    project_id: &str,
    key: &ExtensionKey<'_>,
) -> Result<Option<InstallRow>, StorageError> {
    let owner = project_key(key.scope, project_id);
    let raw = conn
        .query_row(
            &format!(
                "{INSTALL_SELECT}
                 WHERE install_scope = ?1 AND project_id = ?2 AND extension_id = ?3 AND version = ?4"
            ),
            params![key.scope.as_str(), owner, key.extension_id, key.version],
            raw_install,
        )
        .optional()?;
    raw.map(decode_install).transpose()
}

pub(crate) fn require_install(
    conn: &Connection,
    project_id: &str,
    key: &ExtensionKey<'_>,
) -> Result<InstallRow, StorageError> {
    load_install(conn, project_id, key)?.ok_or_else(|| ext_error("extension_not_found"))
}

pub(crate) fn visible_installs(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<InstallRow>, StorageError> {
    let mut stmt = conn.prepare(&format!(
        "{INSTALL_SELECT}
         WHERE (install_scope = 'project' AND project_id = ?1) OR install_scope = 'global'
         ORDER BY install_seq ASC"
    ))?;
    let raws = stmt
        .query_map(params![project_id], raw_install)?
        .collect::<Result<Vec<_>, _>>()?;
    raws.into_iter().map(decode_install).collect()
}

pub(super) fn decode_scope_rule(
    kind: &str,
    id: String,
    state: &str,
) -> Result<ScopeRule, StorageError> {
    let kind = ScopeKind::from_label(kind).ok_or_else(payload_error)?;
    let state = ActivationState::from_label(state).ok_or_else(payload_error)?;
    Ok(ScopeRule {
        scope: ScopeRef { kind, id },
        state,
    })
}

pub(crate) fn install_rules(
    conn: &Connection,
    project_id: &str,
    install_seq: i64,
) -> Result<Vec<ScopeRule>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT scope_kind, scope_id, state FROM extension_activations
         WHERE project_id = ?1 AND install_seq = ?2
         ORDER BY scope_kind, scope_id",
    )?;
    let rows = stmt
        .query_map(params![project_id, install_seq], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(kind, id, state)| decode_scope_rule(&kind, id, &state))
        .collect()
}

pub(super) fn all_project_rules(
    conn: &Connection,
    project_id: &str,
) -> Result<BTreeMap<i64, Vec<ScopeRule>>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT install_seq, scope_kind, scope_id, state FROM extension_activations
         WHERE project_id = ?1 ORDER BY install_seq, scope_kind, scope_id",
    )?;
    let rows = stmt
        .query_map(params![project_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut map: BTreeMap<i64, Vec<ScopeRule>> = BTreeMap::new();
    for (seq, kind, id, state) in rows {
        map.entry(seq)
            .or_default()
            .push(decode_scope_rule(&kind, id, &state)?);
    }
    Ok(map)
}
