use impkeeper_knowledge::{
    IndexTelemetryAction, IndexTelemetryDraft, IndexTelemetryRecord, KnowledgeLayer,
    KnowledgeOrigin, KnowledgeRecord, KnowledgeSource, MAX_TELEMETRY_COUNT, MemoryKind,
    MetadataFilter, ProjectFile, ProjectSnapshot, RETRIEVAL_KIND_ORDER, RetentionClass,
    RetrievalKind, RetrievalSemanticState, RetrievalTelemetryDraft, RetrievalTelemetryRecord,
    SearchRequest, SearchScope, Sensitivity, VerificationStatus, build_project_index,
    compute_invalidation, derive_retrieval_telemetry_draft, extract_diagnostics, extract_imports,
    extract_symbols, parse_project_snapshot, search_knowledge, semantic_backend_status,
    summarize_knowledge_telemetry, validate_index_telemetry_draft, validate_knowledge_record,
    validate_project_snapshot, validate_retrieval_telemetry_draft,
};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn index(&mut self, len: usize) -> usize {
        (self.next() as usize) % len
    }
}

fn random_text(rng: &mut Rng, max_len: usize, adversarial: bool) -> String {
    let alphabet: &[char] = if adversarial {
        &[
            'a', 'Z', '0', ' ', '\n', '\t', '\0', '\u{7f}', 'é', ';', '{', '}', '/', '.', '-',
        ]
    } else {
        &[
            'a', 'b', 'z', '0', '1', ' ', '\n', '\t', '(', ')', '=', ';', '{', '}', '/', '.', '-',
        ]
    };
    let len = rng.index(max_len + 1);
    (0..len)
        .map(|_| alphabet[rng.index(alphabet.len())])
        .collect()
}

#[test]
fn parser_and_index_fuzz_is_deterministic_and_conservative() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let languages = [
        "rust",
        "python",
        "javascript",
        "markdown",
        "unknownlang",
        "",
    ];
    let paths = [
        "src/a.rs",
        "docs/b.md",
        "notes/unknown.xyz",
        "../escape",
        "/abs",
        "a//b",
        "NUL\u{0}",
        "",
    ];
    for iteration in 0..192 {
        let junk = random_text(&mut rng, 64, true);
        let first = parse_project_snapshot(&junk);
        let second = parse_project_snapshot(&junk);
        assert_eq!(first.is_ok(), second.is_ok());
        let mut files = Vec::new();
        let file_count = rng.index(5) + 1;
        for index in 0..file_count {
            let language = languages[rng.index(languages.len())].to_string();
            let path = if rng.index(8) == 0 {
                format!(
                    "p{}x{}{}",
                    rng.index(100),
                    random_text(&mut rng, 6, false),
                    index
                )
            } else {
                paths[rng.index(paths.len())].to_string()
            };
            files.push(ProjectFile {
                path,
                language,
                content: random_text(&mut rng, 80, iteration % 2 == 0),
                revision: format!("r{}", rng.index(10) + 1),
            });
        }
        let snapshot = ProjectSnapshot {
            project_id: "project-alpha".to_string(),
            branch: "main".to_string(),
            worktree: "main".to_string(),
            revision: format!("rev-{iteration}"),
            files,
            pending_edits: if rng.index(4) == 0 {
                vec![random_text(&mut rng, 12, false)]
            } else {
                Vec::new()
            },
            explicit_exclusions: if rng.index(5) == 0 {
                vec![paths[rng.index(paths.len())].to_string()]
            } else {
                Vec::new()
            },
        };
        let first = validate_project_snapshot(&snapshot);
        let second = validate_project_snapshot(&snapshot);
        assert_eq!(first.is_ok(), second.is_ok());
        if first.is_err() {
            continue;
        }
        let build_a = build_project_index(&snapshot).expect("valid snapshot builds");
        let build_b = build_project_index(&snapshot).expect("valid snapshot builds");
        assert_eq!(build_a, build_b, "index build must be deterministic");
        for file in &snapshot.files {
            let symbols_a = extract_symbols(&file.language, &file.content);
            let symbols_b = extract_symbols(&file.language, &file.content);
            assert_eq!(symbols_a, symbols_b);
            assert_eq!(
                extract_imports(&file.language, &file.content),
                extract_imports(&file.language, &file.content)
            );
            assert_eq!(
                extract_diagnostics(&file.content),
                extract_diagnostics(&file.content)
            );
            if file.language == "unknownlang" || file.language.is_empty() {
                assert!(
                    symbols_a.is_empty(),
                    "unknown language invented symbols in iteration {iteration}"
                );
                assert!(
                    extract_imports(&file.language, &file.content).is_empty(),
                    "unknown language invented imports"
                );
            }
        }
        let invalidation = compute_invalidation(&build_a.entries, &snapshot)
            .expect("identical snapshot invalidates cleanly");
        let invalidation_again = compute_invalidation(&build_a.entries, &snapshot)
            .expect("identical snapshot invalidates cleanly");
        assert_eq!(invalidation, invalidation_again);
        assert!(invalidation.records.is_empty());
        assert_eq!(
            invalidation.unchanged_count,
            build_a
                .entries
                .iter()
                .filter(|entry| entry.kind == impkeeper_knowledge::IndexEntryKind::File)
                .count()
        );
    }
}

#[test]
fn telemetry_validation_fuzz_and_summary_overflow_are_deterministic() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let actions = [
        IndexTelemetryAction::Index,
        IndexTelemetryAction::Rebuild,
        IndexTelemetryAction::Prune,
        IndexTelemetryAction::Freshness,
    ];
    let fresh_values = [None, Some(true), Some(false)];
    let kind_pool = [
        RetrievalKind::Exact,
        RetrievalKind::FullText,
        RetrievalKind::Semantic,
        RetrievalKind::Decision,
    ];
    assert_eq!(RETRIEVAL_KIND_ORDER.len(), 9);
    let mut validated_ok = 0usize;
    let mut rejected = 0usize;
    for _ in 0..512 {
        let index_draft = IndexTelemetryDraft {
            project_id: if rng.index(16) == 0 {
                "bad id".to_string()
            } else {
                "project-alpha".to_string()
            },
            task_id: match rng.index(5) {
                0 => None,
                1 => Some("bad task".to_string()),
                _ => Some(format!("task-{}", rng.index(10))),
            },
            branch: if rng.index(12) == 0 {
                String::new()
            } else {
                "main".to_string()
            },
            worktree: "main".to_string(),
            action: actions[rng.index(actions.len())],
            entry_count: [0, 1, 42, MAX_TELEMETRY_COUNT, MAX_TELEMETRY_COUNT + 1][rng.index(5)],
            file_count: rng.index(6) as u32,
            symbol_count: rng.index(6) as u32,
            exclusion_count: rng.index(6) as u32,
            invalidation_count: rng.index(6) as u32,
            fresh: fresh_values[rng.index(fresh_values.len())],
        };
        let first = validate_index_telemetry_draft(&index_draft);
        let second = validate_index_telemetry_draft(&index_draft);
        assert_eq!(first, second);
        match first {
            Ok(()) => validated_ok += 1,
            Err(error) => {
                assert_eq!(error.label(), "knowledge_input");
                rejected += 1;
            }
        }

        let mut kinds = Vec::new();
        for _ in 0..rng.index(5) {
            kinds.push(kind_pool[rng.index(kind_pool.len())]);
        }
        if rng.index(8) == 0 {
            kinds.push(RetrievalKind::Exact);
        }
        let retrieval_draft = RetrievalTelemetryDraft {
            project_id: "project-alpha".to_string(),
            task_id: None,
            query_length: [0, 1, 512, 513][rng.index(4)],
            kinds,
            returned_count: [0, 3, 33][rng.index(3)],
            estimated_tokens: [0, 64, 100_000, 100_001][rng.index(4)],
            token_budget: [64, 8_192, 100_000, 100_001, 63][rng.index(5)],
            max_results: [0, 1, 32, 33][rng.index(4)],
            skipped_quarantined_count: rng.index(4) as u32,
            skipped_global_count: rng.index(4) as u32,
            skipped_expired_count: rng.index(4) as u32,
            skipped_sensitive_count: rng.index(4) as u32,
            skipped_restricted_count: rng.index(4) as u32,
            deduplicated_count: rng.index(4) as u32,
            budget_exhausted: rng.index(2) == 0,
            result_limit_reached: rng.index(2) == 0,
            authorized_sensitive: rng.index(2) == 0,
            semantic_state: [
                RetrievalSemanticState::Disabled,
                RetrievalSemanticState::ScorerMissing,
                RetrievalSemanticState::FixtureSemanticScorer,
            ][rng.index(3)],
            external_requests_issued: [0, 0, 0, 1][rng.index(4)],
        };
        let first = validate_retrieval_telemetry_draft(&retrieval_draft);
        let second = validate_retrieval_telemetry_draft(&retrieval_draft);
        assert_eq!(first, second);
        match first {
            Ok(()) => validated_ok += 1,
            Err(error) => {
                assert_eq!(error.label(), "knowledge_input");
                rejected += 1;
            }
        }
    }
    assert!(
        validated_ok > 0 && rejected > 0,
        "fuzz must cover both outcomes"
    );

    let record = |seq: i64| IndexTelemetryRecord {
        seq,
        project_id: "project-alpha".to_string(),
        task_id: None,
        branch: "main".to_string(),
        worktree: "main".to_string(),
        action: IndexTelemetryAction::Index,
        entry_count: MAX_TELEMETRY_COUNT,
        file_count: 0,
        symbol_count: 0,
        exclusion_count: 0,
        invalidation_count: 0,
        fresh: None,
        recorded_at: 1,
    };
    let records: Vec<IndexTelemetryRecord> = (1..=5).map(record).collect();
    let overflow = summarize_knowledge_telemetry("project-alpha", &records, &[])
        .expect_err("five maximum observations overflow the u32 summary total");
    assert_eq!(overflow.label(), "knowledge_telemetry_overflow");
    let ok = summarize_knowledge_telemetry("project-alpha", &records[..4], &[])
        .expect("four maximum observations fit");
    assert_eq!(ok.index_entry_count_total, MAX_TELEMETRY_COUNT * 4);
    assert_eq!(ok.index_observation_count, 4);
    assert_eq!(ok.index_actions[0].count, 4);
    assert_eq!(ok.index_actions[1].count, 0);
    let foreign = summarize_knowledge_telemetry("project-beta", &records[..1], &[])
        .expect_err("foreign project rows are refused");
    assert_eq!(foreign.label(), "knowledge_input");

    let status = semantic_backend_status();
    assert!(!status.default_enabled);
    assert!(!status.requires_embedding_service);
    assert!(!status.allows_model_download);
    assert!(!status.vector_service_required);
    assert_eq!(status.scorer_mode, "fixture_only");
    assert_eq!(status.external_requests_issued, 0);

    // The reserved global project id is refused by the pure helpers too.
    let mut global_index = index_draft(IndexTelemetryAction::Index, None, 1);
    global_index.project_id = "global".to_string();
    assert_eq!(
        validate_index_telemetry_draft(&global_index)
            .expect_err("global project id is reserved")
            .label(),
        "knowledge_identity"
    );
    let mut global_retrieval = retrieval_draft();
    global_retrieval.project_id = "global".to_string();
    assert_eq!(
        validate_retrieval_telemetry_draft(&global_retrieval)
            .expect_err("global project id is reserved")
            .label(),
        "knowledge_identity"
    );
    let global_summary = summarize_knowledge_telemetry("global", &records[..1], &[])
        .expect_err("global project id is reserved");
    assert_eq!(global_summary.label(), "knowledge_identity");

    // Checked overflow also covers retrieval counter totals.
    let retrieval_record = |seq: i64| RetrievalTelemetryRecord {
        seq,
        project_id: "project-alpha".to_string(),
        task_id: None,
        query_length: 1,
        kinds: vec![RetrievalKind::FullText],
        returned_count: 0,
        estimated_tokens: 0,
        token_budget: 64,
        max_results: 1,
        skipped_quarantined_count: 0,
        skipped_global_count: 0,
        skipped_expired_count: 0,
        skipped_sensitive_count: MAX_TELEMETRY_COUNT,
        skipped_restricted_count: 0,
        deduplicated_count: 0,
        budget_exhausted: false,
        result_limit_reached: false,
        authorized_sensitive: false,
        semantic_state: RetrievalSemanticState::Disabled,
        external_requests_issued: 0,
        recorded_at: 1,
    };
    let retrieval_records: Vec<RetrievalTelemetryRecord> = (1..=5).map(retrieval_record).collect();
    let overflow = summarize_knowledge_telemetry("project-alpha", &[], &retrieval_records)
        .expect_err("five maximum retrieval counters overflow the u32 summary total");
    assert_eq!(overflow.label(), "knowledge_telemetry_overflow");
    let ok = summarize_knowledge_telemetry("project-alpha", &[], &retrieval_records[..4])
        .expect("four maximum retrieval counters fit");
    assert_eq!(
        ok.retrieval_skipped_sensitive_total,
        MAX_TELEMETRY_COUNT * 4
    );
    assert_eq!(ok.retrieval_observation_count, 4);
    assert_eq!(ok.semantic_states[0].count, 4);
}

fn index_draft(
    action: IndexTelemetryAction,
    fresh: Option<bool>,
    entry_count: u32,
) -> IndexTelemetryDraft {
    IndexTelemetryDraft {
        project_id: "project-alpha".to_string(),
        task_id: Some("task-1".to_string()),
        branch: "main".to_string(),
        worktree: "main".to_string(),
        action,
        entry_count,
        file_count: 1,
        symbol_count: 1,
        exclusion_count: 0,
        invalidation_count: 0,
        fresh,
    }
}

fn retrieval_draft() -> RetrievalTelemetryDraft {
    RetrievalTelemetryDraft {
        project_id: "project-alpha".to_string(),
        task_id: Some("task-1".to_string()),
        query_length: 5,
        kinds: vec![RetrievalKind::FullText],
        returned_count: 0,
        estimated_tokens: 64,
        token_budget: 64,
        max_results: 1,
        skipped_quarantined_count: 0,
        skipped_global_count: 0,
        skipped_expired_count: 0,
        skipped_sensitive_count: 0,
        skipped_restricted_count: 0,
        deduplicated_count: 0,
        budget_exhausted: false,
        result_limit_reached: false,
        authorized_sensitive: false,
        semantic_state: RetrievalSemanticState::Disabled,
        external_requests_issued: 0,
    }
}

fn search_request(query: String, kinds: Vec<RetrievalKind>) -> SearchRequest {
    SearchRequest {
        scope: SearchScope {
            project_id: "project-alpha".to_string(),
            task_id: None,
            phase: None,
            language: None,
            role: None,
        },
        query,
        kinds,
        max_results: 8,
        token_budget: 128,
        metadata: MetadataFilter::default(),
        recent_change_paths: Vec::new(),
        semantic_enabled: false,
        include_global_memory: false,
        authorized_sensitive: false,
        now_unix_seconds: 1_800_000_000,
    }
}

fn value_record(title: String, content: String) -> KnowledgeRecord {
    KnowledgeRecord {
        project_id: "project-alpha".to_string(),
        knowledge_id: "k1".to_string(),
        layer: KnowledgeLayer::ProjectKnowledge,
        scope_id: "project:project-alpha".to_string(),
        origin: KnowledgeOrigin::Explicit,
        memory_kind: MemoryKind::Fact,
        title,
        content,
        verification: VerificationStatus::Unverified,
        confidence_percent: 80,
        sensitivity: Sensitivity::Internal,
        retention: RetentionClass::Project,
        revision: 1,
        sources: vec![KnowledgeSource {
            path: "src/lib.rs".to_string(),
            revision: "r1".to_string(),
        }],
        experience: None,
        user_authored: false,
        created_at: 1,
        updated_at: 1,
        expires_at: None,
    }
}

#[test]
fn search_validation_overlong_and_multibyte_boundaries_are_deterministic() {
    // Padded queries are measured by their trimmed characters.
    let padded = search_request(
        format!("{}          ", "a".repeat(505)),
        vec![RetrievalKind::FullText],
    );
    let padded_response = search_knowledge(&[], &[], &padded, &[]).expect("padded query fits");
    let padded_draft = derive_retrieval_telemetry_draft(&padded, &padded_response)
        .expect("padded query derives telemetry");
    assert_eq!(padded_draft.query_length, 505);
    let limit_body = search_request(
        format!("{}    ", "a".repeat(512)),
        vec![RetrievalKind::FullText],
    );
    let limit_response = search_knowledge(&[], &[], &limit_body, &[]).expect("512-char body fits");
    let limit_draft = derive_retrieval_telemetry_draft(&limit_body, &limit_response)
        .expect("512-char body derives telemetry");
    assert_eq!(limit_draft.query_length, 512);
    let overlong = search_request("a".repeat(513), vec![RetrievalKind::FullText]);
    assert!(search_knowledge(&[], &[], &overlong, &[]).is_err());
    let blank = search_request("   ".to_string(), vec![RetrievalKind::FullText]);
    assert!(search_knowledge(&[], &[], &blank, &[]).is_err());

    // Multibyte query boundaries count characters, not bytes.
    let multibyte_ok = search_request("é".repeat(512), vec![RetrievalKind::FullText]);
    let response = search_knowledge(&[], &[], &multibyte_ok, &[]).expect("512 multibyte chars fit");
    assert_eq!(
        derive_retrieval_telemetry_draft(&multibyte_ok, &response)
            .expect("multibyte query derives")
            .query_length,
        512
    );
    let multibyte_over = search_request("é".repeat(513), vec![RetrievalKind::FullText]);
    assert!(search_knowledge(&[], &[], &multibyte_over, &[]).is_err());

    // Overlong titles and contents fail closed with fixed validation labels.
    assert_eq!(
        validate_knowledge_record(&value_record("a".repeat(129), "content".to_string()))
            .expect_err("overlong title")
            .label(),
        "knowledge_input"
    );
    assert_eq!(
        validate_knowledge_record(&value_record("Title".to_string(), "a".repeat(8_193)))
            .expect_err("overlong content")
            .label(),
        "knowledge_input"
    );
    assert!(
        validate_knowledge_record(&value_record("Title".to_string(), "é".repeat(4_096))).is_ok()
    );

    // Snapshot path, content-byte, file-count and multibyte boundary cases.
    let snapshot_with = |files: Vec<ProjectFile>| ProjectSnapshot {
        project_id: "project-alpha".to_string(),
        branch: "main".to_string(),
        worktree: "main".to_string(),
        revision: "rev-1".to_string(),
        files,
        pending_edits: Vec::new(),
        explicit_exclusions: Vec::new(),
    };
    let file = |path: String, content: String| ProjectFile {
        path,
        language: "rust".to_string(),
        content,
        revision: "r1".to_string(),
    };
    assert!(
        validate_project_snapshot(&snapshot_with(vec![file("a".repeat(257), "x".to_string())]))
            .is_err()
    );
    assert!(
        validate_project_snapshot(&snapshot_with(vec![file(
            "src/a.rs".to_string(),
            "x".repeat(65_537)
        )]))
        .is_err()
    );
    assert!(
        validate_project_snapshot(&snapshot_with(vec![file(
            "src/a.rs".to_string(),
            "x".repeat(65_536)
        )]))
        .is_ok()
    );
    assert!(
        validate_project_snapshot(&snapshot_with(vec![file(
            "src/a.rs".to_string(),
            "é".repeat(32_768)
        )]))
        .is_ok()
    );
    assert!(
        validate_project_snapshot(&snapshot_with(vec![file(
            "src/a.rs".to_string(),
            format!("{}a", "é".repeat(32_768))
        )]))
        .is_err()
    );
    let too_many: Vec<ProjectFile> = (0..513)
        .map(|i| file(format!("src/f{i}.rs"), "x".to_string()))
        .collect();
    assert!(validate_project_snapshot(&snapshot_with(too_many)).is_err());
    let full: Vec<ProjectFile> = (0..512)
        .map(|i| file(format!("src/f{i}.rs"), "x".to_string()))
        .collect();
    assert!(validate_project_snapshot(&snapshot_with(full)).is_ok());
    assert!(
        parse_project_snapshot(r#"{"project_id":"project-alpha","branch":"main","worktree":"main","revision":"rev","files":[{"path":"a.rs","language":"rust","content":"\ud800","revision":"r1"}],"pending_edits":[],"explicit_exclusions":[]}"#)
            .is_err()
    );

    // Seeded search validation fuzz.
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let query_pieces = ["alpha", " ", "é", "日本", "beta", "a", "x", " "];
    let kind_pool = [
        RetrievalKind::Exact,
        RetrievalKind::FullText,
        RetrievalKind::Semantic,
    ];
    let mut ok_count = 0usize;
    let mut err_count = 0usize;
    for _ in 0..128 {
        let mut query = (0..rng.index(80) + 1)
            .map(|_| query_pieces[rng.index(query_pieces.len())])
            .collect::<String>();
        if rng.index(8) == 0 {
            let position = query
                .char_indices()
                .nth(rng.index(query.chars().count().max(1)))
                .map(|(index, _)| index)
                .unwrap_or(query.len());
            let control = if rng.index(2) == 0 { "\t" } else { "\u{7f}" };
            query.insert_str(position, control);
        }
        let mut kinds = Vec::new();
        for _ in 0..rng.index(4) + 1 {
            kinds.push(kind_pool[rng.index(kind_pool.len())]);
        }
        if rng.index(8) == 0 {
            kinds.push(RetrievalKind::Exact);
        }
        let mut request = search_request(query, kinds);
        request.max_results = [0, 1, 8, 32, 33][rng.index(5)];
        request.token_budget = [63, 64, 128, 100_000, 100_001][rng.index(5)];
        request.metadata.branch = match rng.index(4) {
            0 => Some("bad branch".to_string()),
            1 => Some("main".to_string()),
            _ => None,
        };
        request.metadata.path_prefix = match rng.index(4) {
            0 => Some("../escape".to_string()),
            1 => Some("docs/".to_string()),
            _ => None,
        };
        request.semantic_enabled = rng.index(2) == 0;
        let first = search_knowledge(&[], &[], &request, &[]);
        let second = search_knowledge(&[], &[], &request, &[]);
        assert_eq!(first.is_ok(), second.is_ok());
        match (first, second) {
            (Ok(first), Ok(second)) => {
                assert_eq!(first.hits, second.hits);
                let draft_a = derive_retrieval_telemetry_draft(&request, &first)
                    .expect("valid search derives telemetry");
                let draft_b = derive_retrieval_telemetry_draft(&request, &second)
                    .expect("valid search derives telemetry");
                assert_eq!(draft_a, draft_b);
                assert_eq!(
                    draft_a.query_length,
                    request.query.trim().chars().count() as u32
                );
                validate_retrieval_telemetry_draft(&draft_a).expect("derived draft validates");
                ok_count += 1;
            }
            (Err(first), Err(second)) => {
                assert_eq!(first.label(), second.label());
                assert_eq!(first.label(), "knowledge_input");
                err_count += 1;
            }
            _ => panic!("search validation fuzz must be deterministic"),
        }
    }
    assert!(
        ok_count > 0 && err_count > 0,
        "fuzz must cover both outcomes"
    );
}
