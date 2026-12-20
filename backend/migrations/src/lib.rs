// SeaORM migration registry. Each m202... file is one versioned schema change.
pub use sea_orm_migration::prelude::*;

mod m20260830_000001_initial_schema;
mod m20260830_000002_auth_constraints;
mod m20260830_000003_task_numbering;
mod m20260830_000004_department_closure;
mod m20260831_000005_user_last_login_at;
mod m20260831_000006_task_attachments;
mod m20260831_000007_task_position;
mod m20260901_000008_task_reviewer;
mod m20260902_000009_user_email;
mod m20260903_000010_task_start_at;
mod m20260903_000011_task_type;
mod m20260903_000012_task_labels;
mod m20260903_000013_task_dependencies;
mod m20260903_000014_notifications;
mod m20260904_000015_attachment_upload_sessions;
mod m20260905_000016_periods;
mod m20260905_000017_period_defer_milestone;
mod m20260918_000018_user_type;
mod m20260918_000019_api_keys;
mod m20260919_000020_task_estimated_hours;
mod m20260919_000021_work_logs;
mod m20260919_000022_webhook_subscriptions;
mod m20260919_000023_webhook_deliveries;
mod m20260919_000024_custom_fields;
mod m20260919_000025_project_templates;
mod m20260919_000026_storage_files;
mod m20260919_000027_task_attachments_refactor;
mod m20260919_000028_wiki_tables;
mod m20260919_000029_wiki_enum_to_text;
mod m20260919_000030_wiki_tsvector_to_text;
mod m20260920_000031_wiki_grants;
mod m20260920_000032_wiki_department_scope;
mod m20260920_000033_drop_wikis_scope_id_fkey;
mod m20260920_000034_wiki_versions_markdown;
mod m20260920_000035_storage_upload_sessions;
mod m20260920_000036_task_attachments_storage_backfill;
mod m20260920_000037_task_attachments_drop_legacy_fields;
mod m20260922_000038_periods_drop_milestone_id;
mod m20260922_000039_wiki_folders;
mod m20260930_000040_operation_logs_audit_fields;
mod m20260930_000041_operation_logs_agent_info;
mod m20261001_000042_operation_logs_review;
mod m20261001_000043_project_transition_rules;
mod m20261001_000044_transition_rules_checks;
mod m20261001_000045_task_wiki_links;
mod m20261001_000046_operation_logs_api_key_index;
mod m20261002_000047_operation_logs_result;
mod m20261002_000048_notifications_nullable_keys;
mod m20261002_000049_alert_events;
mod m20261004_000051_user_must_change_password;
mod m20261004_000052_user_onboarded_at;
mod m20261004_000053_user_onboarding_state;
mod m20261004_000054_invite_links;
mod m20261004_000055_operation_logs_project_module_unify;
mod m20261004_000056_drop_storage_upload_staging;
mod m20261005_000057_operation_logs_hash_chain;
mod m20261005_000058_system_settings;
mod m20261005_000059_alert_events_log_ids;
mod m20261006_000060_invite_links_department;
mod m20261006_000061_wikis_builtin_key;
mod m20261007_000062_milestones_owner;
mod m20261007_000063_wiki_version_kind_bookmark;
mod m20261007_000064_wiki_line_authors;
mod m20261007_000065_alert_rule_ignores;
mod m20261008_000066_wiki_folder_grants;
mod m20261008_000067_wikis_visibility_internet;
mod m20261008_000068_email_notifications;
mod m20261009_000069_email_notify_simplify;
mod m20261009_000070_notifications_wiki_id;
mod m20261009_000071_wiki_references;
mod m20261009_000072_doc_templates;
mod m20261011_000073_tasks_client_request_id;
mod m20261011_000074_task_handovers;
mod m20261011_000075_project_statuses_updated_at;
mod m20261011_000076_notifications_recipient_role;
mod m20261013_000077_api_keys_key_enc;
mod m20261014_000078_pending_changes;
mod m20261014_000079_require_handover_rules;
mod m20261014_000080_webhook_im_channels;
mod m20261014_000081_notifications_log_id;
mod m20261015_000082_allow_incomplete_subtasks_action;
mod m20261015_000083_notifications_risk_level;
mod m20261016_000084_handover_task_types;
mod m20261016_000085_doc_templates_category;
mod m20261016_000086_doc_templates_release_checklist;
mod m20261017_000087_wiki_annotations;
mod m20261019_000088_tasks_resolution;
mod m20261020_000089_search_trgm_indexes;
mod m20261025_000090_pending_change_fields;
mod m20261109_000091_transition_rules_canceled_category;
mod m20261111_000092_invite_links_single_use;
mod m20261114_000093_work_logs_source;
mod m20261122_000095_operation_logs_request_id;
pub mod m20261122_000096_drop_legacy_argon2_api_keys;
mod m20261122_000097_project_repos;
mod m20261122_000098_operation_logs_commit_hash;
mod m20261215_000099_agent_egress_events;
mod m20261215_000100_agent_run_traces;
mod m20261219_000101_agent_audit_key_id;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20260830_000001_initial_schema::Migration),
            Box::new(m20260830_000002_auth_constraints::Migration),
            Box::new(m20260830_000003_task_numbering::Migration),
            Box::new(m20260830_000004_department_closure::Migration),
            Box::new(m20260831_000005_user_last_login_at::Migration),
            Box::new(m20260831_000006_task_attachments::Migration),
            Box::new(m20260831_000007_task_position::Migration),
            Box::new(m20260901_000008_task_reviewer::Migration),
            Box::new(m20260902_000009_user_email::Migration),
            Box::new(m20260903_000010_task_start_at::Migration),
            Box::new(m20260903_000011_task_type::Migration),
            Box::new(m20260903_000012_task_labels::Migration),
            Box::new(m20260903_000013_task_dependencies::Migration),
            Box::new(m20260903_000014_notifications::Migration),
            Box::new(m20260904_000015_attachment_upload_sessions::Migration),
            Box::new(m20260905_000016_periods::Migration),
            Box::new(m20260905_000017_period_defer_milestone::Migration),
            Box::new(m20260918_000018_user_type::Migration),
            Box::new(m20260918_000019_api_keys::Migration),
            Box::new(m20260919_000020_task_estimated_hours::Migration),
            Box::new(m20260919_000021_work_logs::Migration),
            Box::new(m20260919_000022_webhook_subscriptions::Migration),
            Box::new(m20260919_000023_webhook_deliveries::Migration),
            Box::new(m20260919_000024_custom_fields::Migration),
            Box::new(m20260919_000025_project_templates::Migration),
            Box::new(m20260919_000026_storage_files::Migration),
            Box::new(m20260919_000027_task_attachments_refactor::Migration),
            Box::new(m20260919_000028_wiki_tables::Migration),
            Box::new(m20260919_000029_wiki_enum_to_text::Migration),
            Box::new(m20260919_000030_wiki_tsvector_to_text::Migration),
            Box::new(m20260920_000031_wiki_grants::Migration),
            Box::new(m20260920_000032_wiki_department_scope::Migration),
            Box::new(m20260920_000033_drop_wikis_scope_id_fkey::Migration),
            Box::new(m20260920_000034_wiki_versions_markdown::Migration),
            Box::new(m20260920_000035_storage_upload_sessions::Migration),
            Box::new(m20260920_000036_task_attachments_storage_backfill::Migration),
            Box::new(m20260920_000037_task_attachments_drop_legacy_fields::Migration),
            Box::new(m20260922_000038_periods_drop_milestone_id::Migration),
            Box::new(m20260922_000039_wiki_folders::Migration),
            Box::new(m20260930_000040_operation_logs_audit_fields::Migration),
            Box::new(m20260930_000041_operation_logs_agent_info::Migration),
            Box::new(m20261001_000042_operation_logs_review::Migration),
            Box::new(m20261001_000043_project_transition_rules::Migration),
            Box::new(m20261001_000044_transition_rules_checks::Migration),
            Box::new(m20261001_000045_task_wiki_links::Migration),
            Box::new(m20261001_000046_operation_logs_api_key_index::Migration),
            Box::new(m20261002_000047_operation_logs_result::Migration),
            Box::new(m20261002_000048_notifications_nullable_keys::Migration),
            Box::new(m20261002_000049_alert_events::Migration),
            Box::new(m20261004_000051_user_must_change_password::Migration),
            Box::new(m20261004_000052_user_onboarded_at::Migration),
            Box::new(m20261004_000053_user_onboarding_state::Migration),
            Box::new(m20261004_000054_invite_links::Migration),
            Box::new(m20261004_000055_operation_logs_project_module_unify::Migration),
            Box::new(m20261004_000056_drop_storage_upload_staging::Migration),
            Box::new(m20261005_000057_operation_logs_hash_chain::Migration),
            Box::new(m20261005_000058_system_settings::Migration),
            Box::new(m20261005_000059_alert_events_log_ids::Migration),
            Box::new(m20261006_000060_invite_links_department::Migration),
            Box::new(m20261006_000061_wikis_builtin_key::Migration),
            Box::new(m20261007_000062_milestones_owner::Migration),
            Box::new(m20261007_000063_wiki_version_kind_bookmark::Migration),
            Box::new(m20261007_000064_wiki_line_authors::Migration),
            Box::new(m20261007_000065_alert_rule_ignores::Migration),
            Box::new(m20261008_000066_wiki_folder_grants::Migration),
            Box::new(m20261008_000067_wikis_visibility_internet::Migration),
            Box::new(m20261008_000068_email_notifications::Migration),
            Box::new(m20261009_000069_email_notify_simplify::Migration),
            Box::new(m20261009_000070_notifications_wiki_id::Migration),
            Box::new(m20261009_000071_wiki_references::Migration),
            Box::new(m20261009_000072_doc_templates::Migration),
            Box::new(m20261011_000073_tasks_client_request_id::Migration),
            Box::new(m20261011_000074_task_handovers::Migration),
            Box::new(m20261011_000075_project_statuses_updated_at::Migration),
            Box::new(m20261011_000076_notifications_recipient_role::Migration),
            Box::new(m20261013_000077_api_keys_key_enc::Migration),
            Box::new(m20261014_000078_pending_changes::Migration),
            Box::new(m20261014_000079_require_handover_rules::Migration),
            Box::new(m20261014_000080_webhook_im_channels::Migration),
            Box::new(m20261014_000081_notifications_log_id::Migration),
            Box::new(m20261015_000082_allow_incomplete_subtasks_action::Migration),
            Box::new(m20261015_000083_notifications_risk_level::Migration),
            Box::new(m20261016_000084_handover_task_types::Migration),
            Box::new(m20261016_000085_doc_templates_category::Migration),
            Box::new(m20261016_000086_doc_templates_release_checklist::Migration),
            Box::new(m20261017_000087_wiki_annotations::Migration),
            Box::new(m20261019_000088_tasks_resolution::Migration),
            Box::new(m20261020_000089_search_trgm_indexes::Migration),
            Box::new(m20261025_000090_pending_change_fields::Migration),
            Box::new(m20261109_000091_transition_rules_canceled_category::Migration),
            Box::new(m20261111_000092_invite_links_single_use::Migration),
            Box::new(m20261114_000093_work_logs_source::Migration),
            Box::new(m20261122_000095_operation_logs_request_id::Migration),
            Box::new(m20261122_000096_drop_legacy_argon2_api_keys::Migration),
            Box::new(m20261122_000097_project_repos::Migration),
            Box::new(m20261122_000098_operation_logs_commit_hash::Migration),
            Box::new(m20261215_000099_agent_egress_events::Migration),
            Box::new(m20261215_000100_agent_run_traces::Migration),
            Box::new(m20261219_000101_agent_audit_key_id::Migration),
        ]
    }
}
