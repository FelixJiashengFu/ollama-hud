//! UTF-8 RFC 4180 flat measurements. Nested observations remain available
//! in JSON columns. Protect even imported labels against spreadsheet formulae.
use serde_json::Value;
use std::collections::HashMap;
const FIELDS: &str = concat!(
    "id,segment_id,model,digest,architecture,quantization,parameters,size_bytes,",
    "workload,edit_pct,prompt_hash,started_at,started_ms,ctx,observed.slot_context,parallel,queue_ms,",
    "stress_s,batch_id,batch_wall_ms,batch_tps,lane,round,order,pair,",
    "arm,implementation,verified,unverified_fields,phase,trial,seed,temperature,",
    "max_tokens,runner_port,status,error,wall_ms,ttft_ms,load_ms,load_id,",
    "startup_ms,request_load_ms,prefill_ms,decode_ms,server_ms,prompt_tokens,cached_tokens,processed_tokens,",
    "decoded,decode_tps,prefill_tps,chars_per_s,bytes_per_s,output_hash,limit_reached,done_reason,",
    "cache_action,cache_prepare_ms,context_demand,context_used,slot_remaining,remaining_tokens,context_shifted,kv_mib,",
    "compute_mib,weights_mib,offloaded_layers,total_layers,peak_memory_mib,runner_samples,peak_gpu_mib,min_available_mib,swap_mib,",
    "memory_pressure,thermal_pressure,board_scope,cpu_pct,gpu_pct,gpu_temp_c,cpu_w,gpu_w,",
    "power_w,energy_j,energy_source,gpu_j,cpu_j,drafts.task_id,drafts.slot_id,drafts.status,",
    "drafts.source,drafts.confidence,drafts.generated,drafts.accepted,drafts.rejected,drafts.acceptance,drafts.rejection,drafts.contribution,",
    "drafts.verification_steps,drafts.mean_accepted_length,drafts.attempts,drafts.generated_sequences,drafts.accepted_sequences,drafts.draft_ms,drafts.accept_ms,quality.passed,",
    "quality.chars,quality.bytes,quality.cer_pct,quality.constraints_met,quality.validator,quality.edit_attribution,",
    "quality.exact,quality.line_ends_match,quality.edit_distance,quality.target_correct,quality.unexpected_edits,quality.unchanged,",
    "quality.rows_aligned,quality.requested_rows,quality.correct_target_rows,quality.other_rows_changed,",
    "quality.tests_run,quality.tests_passed,quality.missing_definition,params,sampling_observed,raw_timings,observed,",
    "drafts,draft_evidence,quality,samples",
);
const PAIR: &str = "speedup,throughput_speedup,latency_reduction_pct,ttft_change_ms,saved_ms,same_text,energy_saving_pct,warning_codes";
fn field(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Number(_) | Value::Bool(_) => v.to_string(),
        _ => {
            let mut s = v
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| v.to_string());
            if s.trim_start().starts_with(['=', '+', '-', '@']) || s.starts_with(['\t', '\n', '\r'])
            {
                s.insert(0, '\'');
            }
            format!("\"{}\"", s.replace('"', "\"\""))
        }
    }
}
pub fn csv(v: &Value) -> String {
    let pairs: HashMap<_, _> = v["summary"]["pairs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p["on_id"].as_str()?, p)))
        .collect();
    let mut out = format!("experiment_id,{FIELDS},{PAIR}\r\n");
    for row in v["records"].as_array().into_iter().flatten() {
        let p = pairs
            .get(row["id"].as_str().unwrap_or_default())
            .copied()
            .unwrap_or(&Value::Null);
        out.push_str(&field(&v["id"]));
        for key in FIELDS.split(',') {
            out.push(',');
            out.push_str(&field(key.split('.').fold(row, |a, b| &a[b])));
        }
        for key in PAIR.split(',') {
            out.push(',');
            out.push_str(&field(&p[key]));
        }
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn quotes_labels_and_keeps_measured_zero() {
        assert_eq!(field(&json!(" =x,\"a\"")), "\"' =x,\"\"a\"\"\"");
        assert_eq!(field(&json!(0)), "0");
        assert_eq!(field(&json!(-1)), "-1");
        assert_eq!(field(&Value::Null), "");
        let v = json!({"id":"s","records":[{"id":"first"},{"id":"second","drafts":{"generated":0}}],
            "summary":{"pairs":[{"off_id":"first","on_id":"second","speedup":1.23}]}});
        let data = csv(&v);
        assert_eq!(data.lines().count(), 3);
        assert_eq!(data.matches("1.23").count(), 1);
    }
}
