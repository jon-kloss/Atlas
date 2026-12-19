//! SDD 5.2 in first-match order. Paths are relative to the innermost unit.
//! Package names also match submodules, never arbitrary name prefixes.

use super::Archetype;
use super::Archetype::*;

pub(super) struct Rule {
    pub kind: Archetype,
    pub name: &'static str,
    pub files: &'static [&'static str],
    pub imports: &'static [&'static str],
}

pub(super) const RULES: &[Rule] = &[
    Rule {
        kind: Game,
        name: "game",
        files: &[
            "project.godot",
            "ProjectSettings/ProjectVersion.txt",
            "**/*.{tscn,unity,uproject}",
        ],
        imports: &["bevy", "godot", "pygame", "UnityEngine"],
    },
    Rule {
        kind: Mobile,
        name: "mobile",
        files: &["**/AndroidManifest.xml", "**/*.xcodeproj/project.pbxproj"],
        imports: &["react-native", "android.app", "UIKit"],
    },
    Rule {
        kind: Web,
        name: "web",
        files: &[
            "{next,nuxt,svelte,vite}.config.{js,mjs,cjs,ts,mts}",
            "angular.json",
            "pages/**",
            "src/pages/**",
            "routes/**",
            "src/routes/**",
        ],
        imports: &[
            "next",
            "nuxt",
            "react-dom",
            "@angular/core",
            "vue",
            "svelte",
        ],
    },
    Rule {
        kind: Service,
        name: "service",
        files: &["manage.py", "**/asgi.py", "**/wsgi.py"],
        imports: &[
            "express",
            "fastify",
            "koa",
            "@nestjs/core",
            "fastapi",
            "flask",
            "django",
            "axum",
            "actix-web",
            "actix_web",
            "rocket",
            "net/http",
            "github.com/gin-gonic/gin",
            "org.springframework.boot",
            "Microsoft.AspNetCore",
        ],
    },
    Rule {
        kind: Cli,
        name: "cli",
        files: &["__main__.py"],
        imports: &["clap", "argparse", "click", "typer", "commander", "yargs"],
    },
    Rule {
        kind: Data,
        name: "data",
        files: &["**/*.ipynb", "dags/**/*.py", "**/train.py"],
        imports: &["airflow", "tensorflow", "torch", "pyspark", "sklearn"],
    },
    Rule {
        kind: Embedded,
        name: "embedded",
        files: &["**/*.{ld,lds}", "memory.x", "platformio.ini"],
        imports: &["embedded-hal", "embedded_hal", "cortex-m", "cortex_m"],
    },
    Rule {
        kind: Infrastructure,
        name: "infrastructure",
        files: &[
            "**/*.tf",
            "**/kustomization.yaml",
            "**/Chart.yaml",
            ".github/workflows/*.{yml,yaml}",
            ".gitlab-ci.yml",
        ],
        imports: &["pulumi", "@pulumi/pulumi", "aws-cdk-lib"],
    },
];
