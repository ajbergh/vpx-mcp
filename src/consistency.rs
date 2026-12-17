//! Source-bound, independently paged static evidence. No runtime claims.
use anyhow::{Result,bail};
use schemars::JsonSchema;
use serde::{Serialize,Deserialize};
use std::path::Path;
use crate::{change_plan::{self,Fingerprint},mesh_inspect,structured_audit,references};
#[derive(Debug,Default,Serialize,Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query{
    pub expected_source_sha256:String,
    pub mesh_start:Option<usize>,
    pub reference_start:Option<usize>,
    pub finding_start:Option<usize>,
}
#[derive(Debug,Serialize,Deserialize,JsonSchema)]
pub struct Report{
    pub schema_version:u32,pub source:Fingerprint,pub mac_verified:bool,
    pub mesh:mesh_inspect::AuditPage,pub references:references::UnifiedPage,
    pub findings:structured_audit::AuditPage,pub runtime_tested:bool,
    pub policy:String,
}
pub fn audit(path:&Path,q:&Query)->Result<Report>{
    let source=change_plan::fingerprint(path)?;
    if source.sha256!=q.expected_source_sha256{bail!("Source revision mismatch");}
    let mesh=mesh_inspect::audit(path,&mesh_inspect::AuditQuery{
        expected_source_sha256:Some(source.sha256.clone()),start_index:q.mesh_start,limit:Some(4)})?;
    let references=references::unified(path,&references::UnifiedQuery{
        start_index:q.reference_start,limit:Some(25),..Default::default()})?;
    let findings=structured_audit::audit(path,&structured_audit::AuditQuery{
        start_index:q.finding_start,limit:Some(25),..Default::default()})?;
    let mac_verified=crate::apply_plan::require_mac(path).is_ok();
    if change_plan::fingerprint(path)?!=source{bail!("Source changed during consistency audit");}
    Ok(Report{schema_version:1,source,mac_verified,mesh,references,findings,runtime_tested:false,
        policy:"independent_page_cursors_static_stored_and_lexical_evidence_not_runtime_certification".into()})
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn exact_source_required_and_audit_is_read_only()->Result<()>{
        let d=tempfile::tempdir()?;let p=d.path().join("audit.vpx");
        vpin::vpx::new_minimal_vpx(&p)?;
        let source=change_plan::fingerprint(&p)?;
        let mut q=Query{expected_source_sha256:source.sha256.clone(),..Default::default()};
        let report=audit(&p,&q)?;
        assert_eq!(report.source,source);assert!(report.mac_verified);assert!(!report.runtime_tested);
        q.expected_source_sha256="stale".into();assert!(audit(&p,&q).is_err());
        assert_eq!(change_plan::fingerprint(&p)?,source);Ok(())
    }
}
