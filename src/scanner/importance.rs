use std::path::Path;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportanceScore {
    pub score: f32, // 0.0 ~ 1.0
    pub reason: String,
    pub is_noise: bool,
}

pub trait ImportanceScorer: Send + Sync {
    fn score_asset(
        &self,
        path: &Path,
        asset_type: &str,
        size_bytes: Option<i64>,
        mtime_secs: Option<u64>,
    ) -> ImportanceScore;
}

/// 默认内置规则重要性评分引擎（纯规则，0 LLM 开销，纳秒级响应）
pub struct RuleBasedImportanceScorer {
    threshold: f32,
    extra_ignore_patterns: Vec<String>,
}

impl RuleBasedImportanceScorer {
    pub fn new(threshold: f32) -> Self {
        Self {
            threshold: threshold.clamp(0.0, 1.0),
            extra_ignore_patterns: Vec::new(),
        }
    }

    pub fn with_ignore_patterns(threshold: f32, patterns: Vec<String>) -> Self {
        Self {
            threshold: threshold.clamp(0.0, 1.0),
            extra_ignore_patterns: patterns,
        }
    }

    pub fn default_scorer() -> Self {
        Self::new(0.35)
    }
}

/// 判断目录本身是否为 Python 虚拟环境根目录（存在 `pyvenv.cfg` 文件）。
pub fn is_python_venv_dir(dir: &Path) -> bool {
    dir.join("pyvenv.cfg").is_file()
}

/// 判断路径是否位于 Python 虚拟环境目录内部（命中 `site-packages`/`dist-packages`/`.venv`/`venv` 组件，
/// 或在本地存在的祖先目录 8 层内发现 `pyvenv.cfg`）。
pub fn is_inside_python_venv(path: &Path) -> bool {
    for comp in path.components() {
        let s = comp.as_os_str().to_string_lossy();
        if matches!(
            s.as_ref(),
            "site-packages" | "dist-packages" | ".venv" | "venv"
        ) {
            return true;
        }
    }
    let mut cur = path.parent();
    for _ in 0..8 {
        let Some(dir) = cur else {
            break;
        };
        if is_python_venv_dir(dir) {
            return true;
        }
        cur = dir.parent();
    }
    false
}

/// 评估路径是否命中 `[assets].ignore_patterns` 忽略规则
pub fn path_matches_ignore_pattern(path: &Path, pattern: &str) -> bool {
    let raw = pattern.trim();
    if raw.is_empty() {
        return false;
    }
    let norm_path = path.to_string_lossy().replace('\\', "/");
    let lower_path = norm_path.to_lowercase();
    let lower_pat = raw.replace('\\', "/").to_lowercase();

    // 文件扩展/目录后缀通配: *.log / *.tmp / *_wheel_extract / *.whl.extract
    if let Some(ext_suffix) = lower_pat.strip_prefix('*') {
        if !ext_suffix.is_empty() && !ext_suffix.contains('/') {
            if lower_path.ends_with(ext_suffix) {
                return true;
            }
            return path.components().any(|comp| {
                comp.as_os_str()
                    .to_string_lossy()
                    .to_lowercase()
                    .ends_with(ext_suffix)
            });
        }
    }

    // 剥离前后 glob 通配符进行目录组件或子路径匹配
    let cleaned = lower_pat.trim_matches('*').trim_matches('/');
    if cleaned.is_empty() {
        return false;
    }
    if !cleaned.contains('/') {
        for comp in path.components() {
            let cs = comp.as_os_str().to_string_lossy().to_lowercase();
            if cs == cleaned {
                return true;
            }
        }
        return false;
    }
    lower_path.contains(&format!("/{}/", cleaned))
        || lower_path.ends_with(&format!("/{}", cleaned))
        || lower_path == cleaned
}

impl ImportanceScorer for RuleBasedImportanceScorer {
    fn score_asset(
        &self,
        path: &Path,
        _asset_type: &str,
        size_bytes: Option<i64>,
        mtime_secs: Option<u64>,
    ) -> ImportanceScore {
        let mut score = 0.5f32;
        let mut reasons = Vec::new();

        let path_str = path.to_string_lossy().to_lowercase();
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();

        // 0. 确定性高噪音/编译产物/编辑器交换文件一票否决（不被工作区加分抵消）
        let hard_noise_ext = matches!(
            ext.as_str(),
            "pyc" | "pyo" | "swp" | "swx" | "swo" | "tmp" | "log" | "pid" | "sock" | "o" | "a" | "so" | "dylib"
        );
        let hard_noise_name = matches!(
            file_name.as_str(),
            "cachedir.tag" | ".rustc_info.json" | ".ds_store" | "thumbs.db" | "desktop.ini"
        ) || file_name.ends_with('~')
            || file_name.ends_with(".min.js")
            || file_name.ends_with(".min.css")
            || file_name.ends_with(".bundle.js");
        let hard_noise_dir = path_str.contains("/.git/")
            || path_str.contains("/node_modules/")
            || path_str.contains("/__pycache__/")
            || path_str.contains("/.agent-body/")
            || path_str.contains("/.state/")
            || path_str.contains("/target/debug/")
            || path_str.contains("/target/release/")
            || path_str.contains("/site-packages/")
            || path_str.contains("/dist-packages/")
            || path_str.contains("/.venv/")
            || path_str.contains("/venv/")
            || path_str.contains("/.mypy_cache/")
            || path_str.contains("/.ruff_cache/")
            || path_str.contains("/.tox/")
            || path_str.contains("/.next/")
            || path_str.contains("/.nuxt/")
            || path_str.contains("/pg_wal/")
            || path_str.contains("/pg_xact/")
            || path_str.contains("/pg_multixact/")
            || path_str.contains("/pg_subtrans/")
            || path_str.contains("/pg_stat/")
            || path_str.contains("/.pytest_cache/")
            || path_str.contains("_wheel_extract/")
            || path_str.contains(".whl.extract/")
            || is_pgdata_rel_file(&path_str, &file_name, &ext)
            || is_inside_python_venv(path);

        if hard_noise_ext || hard_noise_name || hard_noise_dir {
            return ImportanceScore {
                score: 0.05,
                reason: "确定性阻断: 编译缓存/临时交换/日志/PG数据块/黑名单路径噪声".to_string(),
                is_noise: true,
            };
        }

        if self
            .extra_ignore_patterns
            .iter()
            .any(|pat| path_matches_ignore_pattern(path, pat))
        {
            return ImportanceScore {
                score: 0.05,
                reason: "命中配置 assets.ignore_patterns 忽略规则".to_string(),
                is_noise: true,
            };
        }

        // 1. 路径核心度评估
        if path_str.contains("/work/") || path_str.contains("/shared_proj/") || path_str.contains("/skills/") || path_str.contains("/note/") {
            score += 0.25;
            reasons.push("位于用户核心工作/沉淀目录 (+0.25)");
        } else if path_str.contains("/tmp/") || path_str.contains("/temp/") || path_str.contains("/target/") || path_str.contains("/cache/") || path_str.contains("/.cache/") {
            score -= 0.35;
            reasons.push("位于临时/构建缓存目录 (-0.35)");
        }

        // 2. 噪声路径命中 (logs)
        if path_str.contains("/logs/") {
            score -= 0.50;
            reasons.push("命中日志目录路径 (-0.50)");
        }

        // 3. 文件扩展名价值评估
        match ext.as_str() {
            "rs" | "py" | "go" | "cpp" | "c" | "h" | "hpp" | "ts" | "js" | "sql" | "sh" => {
                score += 0.20;
                reasons.push("核心源码工程脚本 (+0.20)");
            }
            "md" | "org" | "txt" | "pdf" | "html" | "rst" | "docx" | "pptx" | "xlsx" => {
                score += 0.15;
                reasons.push("知识文档资料 (+0.15)");
            }
            "toml" | "json" | "yaml" | "yml" | "ini" | "conf" | "service" | "xml" => {
                score += 0.10;
                reasons.push("关键系统/工程配置 (+0.10)");
            }
            "csv" | "tsv" | "jsonl" | "ndjson" | "parquet" | "db" | "sqlite" | "sqlite3"
            | "duckdb" | "svg" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "wav"
            | "mp3" | "ogg" | "flac" | "m4a" | "aac" | "mp4" | "webm" | "mov" | "mkv"
            | "avi" => {
                score += 0.08;
                reasons.push("结构化数据/媒体资产 (+0.08)");
            }
            "tmp" | "bak" | "swp" | "lock" | "pid" | "sock" | "pyc" => {
                score -= 0.30;
                reasons.push("临时暂存/中间锁文件 (-0.30)");
            }
            _ => {}
        }

        // 4. 文件尺寸与空文件评估
        if let Some(size) = size_bytes {
            if size == 0 {
                score -= 0.30;
                reasons.push("0字节空文件 (-0.30)");
            } else if size > 100 * 1024 * 1024 {
                score -= 0.20;
                reasons.push("超大单体文件 (>100MB) (-0.20)");
            }
        }

        // 5. 修改时间时效性（若传入）
        if let Some(mtime) = mtime_secs {
            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(mtime);

            if now_secs >= mtime {
                let age_days = (now_secs - mtime) / 86400;
                if age_days <= 7 {
                    score += 0.15;
                    reasons.push("近7天内高频活跃更新 (+0.15)");
                } else if age_days > 90 {
                    score -= 0.10;
                    reasons.push("超过90天未更新 (-0.10)");
                }
            }
        }

        let final_score = score.clamp(0.0, 1.0);
        let is_noise = final_score < self.threshold;

        ImportanceScore {
            score: final_score,
            reason: reasons.join("; "),
            is_noise,
        }
    }
}

/// 噪声过滤器
pub struct NoiseFilter {
    scorer: Box<dyn ImportanceScorer>,
}

impl Default for NoiseFilter {
    fn default() -> Self {
        Self {
            scorer: Box::new(RuleBasedImportanceScorer::default_scorer()),
        }
    }
}

impl NoiseFilter {
    pub fn new(scorer: Box<dyn ImportanceScorer>) -> Self {
        Self { scorer }
    }

    pub fn with_threshold(threshold: f32) -> Self {
        Self {
            scorer: Box::new(RuleBasedImportanceScorer::new(threshold)),
        }
    }

    pub fn with_ignore_patterns(patterns: Vec<String>) -> Self {
        Self {
            scorer: Box::new(RuleBasedImportanceScorer::with_ignore_patterns(0.35, patterns)),
        }
    }

    /// 判定是否应当入库录入资产
    pub fn should_record(
        &self,
        path: &Path,
        asset_type: &str,
        size_bytes: Option<i64>,
        mtime_secs: Option<u64>,
    ) -> (bool, ImportanceScore) {
        let score = self.scorer.score_asset(path, asset_type, size_bytes, mtime_secs);
        (!score.is_noise, score)
    }
}

/// 判定是否为 PostgreSQL PGDATA 底层原始表文件块 (如 .../base/16384/1259 或 .../base/5/2610_fsm)
fn is_pgdata_rel_file(path_lower: &str, file_name: &str, ext: &str) -> bool {
    if !ext.is_empty() || !path_lower.contains("/base/") {
        return false;
    }
    let core = file_name
        .strip_suffix("_fsm")
        .or_else(|| file_name.strip_suffix("_vm"))
        .or_else(|| file_name.strip_suffix("_init"))
        .unwrap_or(file_name);
    !core.is_empty() && core.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_importance_scoring_rules() {
        let filter = NoiseFilter::default();

        // 1. 核心目录下的 Rust 源码
        let path1 = Path::new("/root/new/work/agent-body/src/main.rs");
        let (record1, s1) = filter.should_record(path1, "script", Some(1024), None);
        assert!(record1, "核心 Rust 源码必须被记录");
        assert!(s1.score >= 0.7, "核心源码得分应高: {}", s1.score);

        // 2. 临时目录下的 log 文件
        let path2 = Path::new("/root/new/tmp/debug.log");
        let (record2, s2) = filter.should_record(path2, "other", Some(500), None);
        assert!(!record2, "临时目录 log 文件必须被过滤判定为噪声");
        assert!(s2.score < 0.35, "临时 log 得分应低于阈值: {}", s2.score);

        // 3. node_modules 内部依赖
        let path3 = Path::new("/root/new/work/my_web/node_modules/lodash/index.js");
        let (record3, s3) = filter.should_record(path3, "script", Some(2000), None);
        assert!(!record3, "node_modules 内部文件必须被过滤判定为噪声");
        assert!(s3.is_noise);

        // 4. 0 字节空文件
        let path4 = Path::new("/root/new/tmp/empty.tmp");
        let (record4, _) = filter.should_record(path4, "other", Some(0), None);
        assert!(!record4, "0 字节临时文件必须被过滤");
    }

    #[test]
    fn test_custom_ignore_patterns_block_assets() {
        let filter = NoiseFilter::with_ignore_patterns(vec![
            "vendor_cache".to_string(),
            "*.bak".to_string(),
            "build/generated/**".to_string(),
        ]);

        let (rec_ok, _) = filter.should_record(
            Path::new("/tmp/myproj/src/lib.rs"),
            "script",
            Some(512),
            None,
        );
        assert!(rec_ok, "正常源码不应被误拦");

        let (rec_dir, s_dir) = filter.should_record(
            Path::new("/tmp/myproj/vendor_cache/mod.rs"),
            "script",
            Some(512),
            None,
        );
        assert!(!rec_dir && s_dir.is_noise, "自定义忽略目录应被阻断");

        let (rec_ext, _) = filter.should_record(
            Path::new("/tmp/myproj/notes/draft.bak"),
            "other",
            Some(512),
            None,
        );
        assert!(!rec_ext, "自定义后缀通配 *.bak 应被阻断");

        let (rec_sub, _) = filter.should_record(
            Path::new("/tmp/myproj/build/generated/out.rs"),
            "script",
            Some(512),
            None,
        );
        assert!(!rec_sub, "自定义子路径 build/generated/** 应被阻断");
    }

    #[test]
    fn test_venv_and_minified_noise_filters() {
        let filter = NoiseFilter::default();

        // 1. site-packages 路径阻断
        let (rec_sp, _) = filter.should_record(
            Path::new("/root/new/work/proj/lib/python3.13/site-packages/pkg/mod.py"),
            "script",
            Some(512),
            None,
        );
        assert!(!rec_sp, "site-packages 内文件必须被阻断");

        // 2. 自定义命名的 Python venv（存在 pyvenv.cfg）
        let tmp = tempfile::tempdir().expect("tempdir");
        let venv_root = tmp.path().join("h2venv");
        let deep_file = venv_root.join("bin").join("helper.py");
        std::fs::create_dir_all(deep_file.parent().unwrap()).expect("mkdir");
        std::fs::write(venv_root.join("pyvenv.cfg"), "home = /usr/bin\n").expect("write pyvenv.cfg");
        std::fs::write(&deep_file, "print(1)\n").expect("write helper.py");
        assert!(is_python_venv_dir(&venv_root));
        assert!(is_inside_python_venv(&deep_file));
        let (rec_venv, _) = filter.should_record(&deep_file, "script", Some(16), None);
        assert!(!rec_venv, "pyvenv.cfg 识别的自定义 venv 内文件必须被阻断");

        // 3. minified JS/CSS/bundle 噪声阻断
        for name in ["vendor.min.js", "app.min.css", "chunk.bundle.js"] {
            let p = tmp.path().join(name);
            let (rec, _) = filter.should_record(&p, "script", Some(1024), None);
            assert!(!rec, "{} 必须被判定为噪声", name);
        }
    }
}
