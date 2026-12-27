//! Projects dual-store: Obsidian frontmatter discovery, private per-project
//! agent state (`<state_dir>/projects/<slug>/`), and turn-time context assembly.

pub mod frontmatter;
pub mod scan;
pub mod store;

pub use frontmatter::{
    FrontmatterSpan, FrontmatterValue, MAX_FRONTMATTER_BYTES, ProjectFrontmatter, ProjectStatus,
    file_fingerprint, find_frontmatter_span, format_yaml_scalar, normalize_iso_date,
    parse_frontmatter, patch_frontmatter_file, patch_frontmatter_str, slugify,
    starts_with_frontmatter, strip_frontmatter, validate_slug, ymd_to_day_number,
};
pub use scan::{
    DuplicateSlugIssue, FolderIssue, OrphanedStateDir, ParseErrorIssue, ProjectCacheEntry,
    ProjectDoctorReport, ProjectSummary, doctor, expand_tilde_path, get_project, index_cache_path,
    list_projects, local_today_ymd,
};
pub use store::{
    AgentProjectConfig, CreateProjectOpts, ProjectDetail, ProjectSubpage, append_project_memory,
    check_project_memory, create_project, effective_project_memory_max_chars,
    find_projects_for_cwd, inspect_project_memory, list_project_docs, list_project_subpages,
    load_agent_config, load_project_detail, project_agent_config_path, project_docs_dir,
    project_memory_path, project_state_dir, rename_project, render_active_projects_index,
    render_project_turn_context, save_agent_config, update_project_meta, write_project_memory,
};
