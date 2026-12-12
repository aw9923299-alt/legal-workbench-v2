//! Deliberate, offline recording. Emits only the synthetic JSON to stdout.
use lw_kernel::*;
use lw_runtime::{CassetteRunner, pins};
use lw_storage::{Store, Vault};
use std::fs;
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let now = 1797000000000;
    let db = Store::open(&root.join("db"), now).await?;
    let vault = Vault::open(&root.join("vault"))?;
    let mut tape = CassetteRunner::default();
    for (i, stage, term, basis, issue, risk, action, missing) in [
        (
            "01",
            Stage::ContractReview,
            "责任上限",
            "原则上以相关订单已付及应付价款为累计责任上限。",
            "上限如何计算，哪些责任应另行确认？",
            "仅写单笔上限可能遗漏累计口径。",
            "写明订单范围、计算基数和适用对象，单列重大过失。",
            "订单与价款明细",
        ),
        (
            "03",
            Stage::LaborEmployment,
            "民主程序",
            "核对适用制度的民主程序、协商和公示记录。",
            "制度制定和送达证据是否完整？",
            "缺少签收记录会妨碍适用版本核对。",
            "先核对讨论纪要、公示及签收记录。",
            "公示和签收记录",
        ),
        (
            "04",
            Stage::DisputeComplaint,
            "异议提出时间",
            "核对验收异议提出时间及整改复验。",
            "签收能否证明已验收？",
            "直接把签收视作验收会遗漏异议。",
            "对照合同、往来和履约记录整理时间线。",
            "验收与整改记录",
        ),
        (
            "05",
            Stage::IpCopyright,
            "授权链",
            "逐一核对素材来源和权利人至使用方的授权链。",
            "全部素材是否都能追溯至权利人？",
            "转授权缺口可能导致使用超出约定。",
            "逐项登记图片、音乐和字体并核对授权。",
            "授权文件及素材清单",
        ),
        (
            "06",
            Stage::LegalConsultation,
            "对外承诺",
            "涉及对外承诺的咨询应提交法务审核。",
            "答复是否包含对外承诺？",
            "直接答复可能越过审核。",
            "列明拟答复内容并提交核验。",
            "拟答复原文",
        ),
    ] {
        let path = fs::read_dir(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/synthetic_corpus_v1"
        ))?
        .flat_map(|d| fs::read_dir(d.unwrap().path()).unwrap())
        .flatten()
        .find(|f| f.file_name().to_string_lossy().starts_with(i))
        .unwrap();
        let name = path.file_name();
        fs::copy(
            path.path(),
            root.join("vault/workspace/dropzone").join(&name),
        )?;
        let mut m = db
            .import_dropzone_file(&vault, name.to_str().unwrap(), now)
            .await?
            .version
            .meta;
        m.pool = AuthorityPool::VerifiedCurrent;
        m.role = Role::Formal;
        m.category = if matches!(i, "04" | "06") {
            Category::BusinessRule
        } else {
            Category::CompanyPolicy
        };
        m.verified_by = Some("合成核验".into());
        m.valid_from = Some("2024-01-01".into());
        db.update_knowledge_metadata(&m, now).await?;
        let q = Question {
            matter: "合成演示".into(),
            question: term.into(),
            stage,
        };
        let p = db.prepare_opinion(q, pins(stage), true, now).await?;
        let hit = p
            .sources()
            .iter()
            .find(|h| h.version.source_filename.starts_with(i) && !h.text_content.starts_with('#'))
            .unwrap();
        let claim = |s: &str| {
            vec![Claim {
                text: s.into(),
                source_refs: vec![hit.chunk_id.clone()],
            }]
        };
        let o = Opinion {
            clause_edit_proposals: if stage == Stage::ContractReview {
                vec![ClauseEditProposal {
                    clause_path: "第八条".into(),
                    quote_excerpt: "责任上限为全部价款".into(),
                    suggested_text: "责任上限为相关订单已付及应付价款".into(),
                    risk_level: "高".into(),
                    rationale: "避免责任扩大至全部订单".into(),
                    negotiation_floor: "限于相关订单".into(),
                    operation: EditKind::ReplaceText,
                    source_refs: vec![hit.chunk_id.clone()],
                }]
            } else {
                vec![]
            },
            authorization_chain: if stage == Stage::IpCopyright {
                vec![AuthorizationLink {
                    subject: "合成课件".into(),
                    licensor: "原作者".into(),
                    licensee: "合成业务方".into(),
                    scope: "线上使用".into(),
                    evidence: "授权条款".into(),
                    gap: "需核转授权".into(),
                    source_refs: vec![hit.chunk_id.clone()],
                }]
            } else {
                vec![]
            },
            labor_checks: if stage == Stage::LaborEmployment {
                vec![LaborCheck {
                    substantive: "实体依据待核".into(),
                    procedural: "核对民主程序".into(),
                    milestone: "公示前".into(),
                    gap: "会议和签收记录".into(),
                    source_refs: vec![hit.chunk_id.clone()],
                }]
            } else {
                vec![]
            },
            timeline: if stage == Stage::DisputeComplaint {
                vec![DisputeEvent {
                    date: "2026-01-01".into(),
                    event: "合成验收争议".into(),
                    source_refs: vec![hit.chunk_id.clone()],
                }]
            } else {
                vec![]
            },
            claim_map: if stage == Stage::DisputeComplaint {
                vec![ClaimEvidence {
                    claim: "价款请求".into(),
                    evidence: "合成验收单".into(),
                    purpose: "证明交付".into(),
                    gap: "签收待补".into(),
                    source_refs: vec![hit.chunk_id.clone()],
                }]
            } else {
                vec![]
            },

            facts: claim(&format!(
                "合成测试仅提供《{}》，未提供个案材料。",
                hit.version.title
            )),
            issues: claim(issue),
            analysis: claim(&format!("{} 需先取得{}。", basis, missing)),
            risks: claim(risk),
            recommended_actions: claim(action),
            formal_legal_basis: claim(basis),
            missing_information: vec![missing.into()],
            specialist: vec![Section {
                field: stage.fields()[0].into(),
                items: claim(action),
            }],
            confidence_percent: 75,
        };
        o.validate(stage, p.sources())?;
        tape.record(p.input(), o)?;
    }
    println!("{}", serde_json::to_string_pretty(&tape)?);
    Ok(())
}
