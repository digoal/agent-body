fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/logs/HEAD");

    // 可复现构建时间：优先 SOURCE_DATE_EPOCH，其次使用当前提交的提交时间。
    let now = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|epoch| {
            let gnu = std::process::Command::new("date")
                .args(["-u", "-d", &format!("@{}", epoch), "+%Y-%m-%dT%H:%M:%SZ"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
            gnu.or_else(|| {
                std::process::Command::new("date")
                    .args(["-u", "-r", &epoch, "+%Y-%m-%dT%H:%M:%SZ"])
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            })
        })
        .or_else(|| {
            std::process::Command::new("git")
                .args(["show", "-s", "--format=%cI", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=BUILD_TIMESTAMP={}", now);

    // 编译目标平台信息（交叉编译时准确反映目标 OS/架构而非宿主机）
    let target_os = std::env::var("CARGO_CFG_TARGET_OS")
        .unwrap_or_else(|_| std::env::consts::OS.to_string());
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH")
        .unwrap_or_else(|_| std::env::consts::ARCH.to_string());
    println!("cargo:rustc-env=BUILD_OS={}", target_os);
    println!("cargo:rustc-env=BUILD_ARCH={}", target_arch);

    // Git commit hash（容器/源码压缩包无 .git 目录时安全降级为 "unknown"）
    let git_hash = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=BUILD_GIT_HASH={}", git_hash);
}
