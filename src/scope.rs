//! scope.rs —— L0 范围裁剪：黑白名单 + 应用画像 + .IPGSD 红线。
//! 全部零 IO，纯路径判断。

use std::path::Path;

/// TSD 魔数（文件头 16 字节）：b"%TSD-Header-###%"
pub const TSD_MAGIC: &[u8; 16] = b"%TSD-Header-###%";

/// 绝对红线：.IPGSD 文件/目录永不读取（会破坏 TSD 解密元数据）。
pub fn is_forbidden(p: &Path) -> bool {
    for comp in p.components() {
        if let Some(s) = comp.as_os_str().to_str() {
            // 组件级匹配（.IPGSD 目录）+ 文件名后缀匹配（xxx.md.IPGSD——
            // 2026-11-26 批量修复实测：modify_backup 下的 IPGSD 元数据文件
            // 以后缀形式存在，组件精确匹配漏判，python 读被 DLP Permission
            // denied 拦截）
            let lower = s.to_ascii_lowercase();
            if lower == ".ipgsd" || lower.ends_with(".ipgsd") {
                return true;
            }
        }
    }
    false
}

/// 应用数据目录画像：密文高发区（受信进程写入目标）。
pub const APP_DATA_DIRS: &[&str] = &[
    ".zcode", ".workbuddy", ".codebuddy", ".trae-cn", ".trae", ".dsh", ".vscode",
    ".claude", ".cursor", ". Continue", // 占位防止拼写变体
];

/// 构建产物目录名。
pub const BUILD_DIR_NAMES: &[&str] = &["out", "dist", "build", ".next", "target", "release"];

/// 包管理目录名。
#[allow(dead_code)]
pub const PKG_DIR_NAMES: &[&str] = &["node_modules", "site-packages", ".venv", "venv"];

/// L0 裁剪决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeDecision {
    /// 进入漏斗（继续 L1）
    Scan,
    /// 跳过：系统/缓存/无意义路径
    Skip,
    /// 红线：.IPGSD，连枚举结果都不应保留
    Forbidden,
}

/// 判断路径是否值得进入漏斗。仅依据路径字符串与文件大小。
pub fn decide(p: &Path, is_dir: bool) -> ScopeDecision {
    if is_forbidden(p) {
        return ScopeDecision::Forbidden;
    }
    let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
        return ScopeDecision::Skip;
    };
    let lower = name.to_ascii_lowercase();

    // 文件级：.git 内部文件（任意层级）一律跳过——受信 git 写出密文落盘是
    // 正常态（git 透明读写自己的对象库），报告它们只会制造噪音
    for comp in p.components() {
        if let Some(s) = comp.as_os_str().to_str() {
            if s.eq_ignore_ascii_case(".git") {
                return ScopeDecision::Skip;
            }
        }
    }

    // 本工具自己的备份文件跳过：备份是密文原件的改名，再扫会命中、再修会
    // 产生 bak-of-bak 链式备份（2026-11-25 批量修复实测）。
    // 同类规则覆盖手工备份目录命名（.mcp-cipher-bak-* 等，2026-11-26 实测：
    // 密文备份件不该计入待修目标）
    if lower.contains(".tsd-healer-bak-") || lower.contains("cipher-bak-") {
        return ScopeDecision::Skip;
    }

    if is_dir {
        // 目录级裁剪：git 内部对象由 git 自管；缓存无价值
        match lower.as_str() {
            // 注：__pycache__ 不剪——TSD 环境 python 写态会翻转，密文 pyc
            // 会导致模块加载失败（2026-11-26 全盘对账实测 10 个密文 pyc）
            ".git" | "__macosx" | "recycle.bin" | "$recycle.bin"
            | "system volume information" => return ScopeDecision::Skip,
            _ => return ScopeDecision::Scan,
        }
    }

    // 文件级裁剪
    match lower.as_str() {
        // 官方空文件/占位符：不判密文（0 字节或极小）
        ".gitkeep" | ".gitignore" | ".keep" => return ScopeDecision::Skip,
        // 系统级大文件
        "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "dumpstack.log.tmp" => {
            return ScopeDecision::Skip
        }
        _ => {}
    }

    // 扩展名裁剪：天然非密文目标（媒体/字体/二进制大资产，TSD 不碰且误报源）
    const MEDIA_EXT: &[&str] = &[
        "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "mp4", "mkv", "avi",
        "mov", "wmv", "flv", "mp3", "flac", "wav", "aac", "ogg", "wma", "zip", "7z",
        "rar", "gz", "xz", "zst", "bz2", "tar", "iso", "exe", "dll", "sys", "msi",
        "ttf", "otf", "woff", "woff2", "pdf", "woff.ttf", "cab", "chm", "hlp",
    ];
    if let Some(ext) = lower.rsplit('.').next() {
        if MEDIA_EXT.contains(&ext) {
            return ScopeDecision::Skip;
        }
    }

    ScopeDecision::Scan
}

/// L1 之后的文件分类画像（供 classify.rs 修复通道预判）。
pub fn path_profile(p: &Path) -> PathProfile {
    let s = p.to_string_lossy().to_ascii_lowercase().replace('\\', "/");
    let parts: Vec<&str> = s.split('/').collect();

    if parts.contains(&"node_modules") {
        return PathProfile::NpmPackage;
    }
    if parts.contains(&"site-packages") {
        return PathProfile::PipPackage;
    }
    if parts.iter().any(|x| BUILD_DIR_NAMES.contains(x)) {
        return PathProfile::BuildArtifact;
    }
    // 应用数据目录：路径中出现 .zcode/.workbuddy 等
    if parts.iter().any(|x| APP_DATA_DIRS.iter().any(|d| x == &d.to_ascii_lowercase())) {
        return PathProfile::AppData;
    }
    PathProfile::Other
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathProfile {
    NpmPackage,
    PipPackage,
    BuildArtifact,
    AppData,
    Other,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_ipgsd() {
        assert_eq!(decide(Path::new("D:/x/.IPGSD/data"), false), ScopeDecision::Forbidden);
        assert_eq!(decide(Path::new("C:/Users/q/.ipgsd"), false), ScopeDecision::Forbidden);
    }

    #[test]
    fn skips_media_and_system() {
        assert_eq!(decide(Path::new("a/photo.PNG"), false), ScopeDecision::Skip);
        assert_eq!(decide(Path::new("a/lib.exe"), false), ScopeDecision::Skip);
        assert_eq!(decide(Path::new("C:/pagefile.sys"), false), ScopeDecision::Skip);
        assert_eq!(decide(Path::new("a/.git"), true), ScopeDecision::Skip);
    }

    #[test]
    fn scans_normal_files() {
        assert_eq!(decide(Path::new("a/db.sqlite"), false), ScopeDecision::Scan);
        assert_eq!(decide(Path::new("a/main.rs"), false), ScopeDecision::Scan);
        assert_eq!(decide(Path::new("a/config.json"), false), ScopeDecision::Scan);
    }

    #[test]
    fn skips_healer_backups() {
        assert_eq!(
            decide(Path::new("a/format.json.tsd-healer-bak-1795599990"), false),
            ScopeDecision::Skip
        );
        assert_eq!(
            decide(Path::new("a/bak.tsd-healer-bak-123.tsd-healer-bak-456"), false),
            ScopeDecision::Skip
        );
    }

    #[test]
    fn skips_git_internals() {
        assert_eq!(decide(Path::new("r/.git/hooks/pre-commit"), false), ScopeDecision::Skip);
        assert_eq!(decide(Path::new("r/.git/objects/ab/cdef"), false), ScopeDecision::Skip);
        // 仓库正常文件不受影响
        assert_eq!(decide(Path::new("r/src/main.rs"), false), ScopeDecision::Scan);
    }

    #[test]
    fn profiles() {
        assert_eq!(path_profile(Path::new("D:/w/p/node_modules/x/y.js")), PathProfile::NpmPackage);
        assert_eq!(path_profile(Path::new("C:/Users/q/.zcode/cli/db/db.sqlite")), PathProfile::AppData);
    }
}

#[cfg(test)]
mod ipgsd_suffix_tests {
    use super::*;

    #[test]
    fn ipgsd_suffix_files_are_forbidden() {
        // IPGSD 后缀文件（xxx.md.IPGSD）与目录（.IPGSD/）都必须被红线拦截
        // （2026-11-26 批量修复实测：组件精确匹配漏掉后缀形式）
        assert_eq!(
            decide(Path::new("C:/x/modify_backup/11.d.abc.Lint规则.md.IPGSD"), false),
            ScopeDecision::Forbidden
        );
        assert_eq!(
            decide(Path::new("C:/x/.IPGSD/data"), false),
            ScopeDecision::Forbidden
        );
        assert_eq!(
            decide(Path::new("C:/x/normal.md.ipgsd"), false),
            ScopeDecision::Forbidden
        );
    }
}
