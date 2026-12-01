import { spawnSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const tauriCli = fileURLToPath(new URL("../node_modules/@tauri-apps/cli/tauri.js", import.meta.url));
const upstream = "https://github.com";

function decodePublicKey(publicKey) {
  const decoded = Buffer.from(publicKey, "base64");
  const [comment, key] = decoded.toString("utf8").trimEnd().split("\n");
  const keyBytes = Buffer.from(key || "", "base64");
  if (
    decoded.toString("base64") !== publicKey ||
    !comment.startsWith("untrusted comment: ") ||
    keyBytes.length !== 42 ||
    keyBytes.subarray(0, 2).toString() !== "Ed" ||
    keyBytes.toString("base64") !== key
  ) {
    throw new Error("The Tauri updater public key must be the base64-encoded minisign public key file.");
  }
  return decoded;
}

function expectedAssets(version) {
  return [
    { target: "darwin-aarch64", name: `Whisp_${version}_aarch64.app.tar.gz`, artifact: "release-mac-arm64" },
    { target: "darwin-x86_64", name: `Whisp_${version}_x64.app.tar.gz`, artifact: "release-mac-x64" },
    { target: "linux-x86_64", name: `Whisp_${version}_amd64.AppImage` },
    { target: "linux-x86_64-deb", name: `Whisp_${version}_amd64.deb` },
    { target: "linux-x86_64-rpm", name: `Whisp-${version}-1.x86_64.rpm` },
    { target: "windows-x86_64", name: `Whisp_${version}_x64-setup.exe` },
    { target: "windows-x86_64-msi", name: `Whisp_${version}_x64_en-US.msi` },
  ];
}

export function publishUpdater({ artifactsDir, releaseDir, repository, tag, publicKey, notes, env = process.env }) {
  if (!/^[\w.-]+\/[\w.-]+$/.test(repository || "") || !/^v\d+\.\d+\.\d+$/.test(tag || "")) {
    throw new Error("An OWNER/REPO repository and a vMAJOR.MINOR.PATCH tag are required.");
  }
  const keyContents = decodePublicKey(publicKey);
  const {
    TAURI_SIGNING_PRIVATE_KEY: privateKey,
    TAURI_SIGNING_PRIVATE_KEY_PATH: privateKeyPath,
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: password,
    ...verifyEnv
  } = env;
  if (!privateKey && !privateKeyPath) {
    throw new Error("The TAURI_SIGNING_PRIVATE_KEY secret is missing.");
  }
  const signEnv = {
    ...verifyEnv,
    ...(privateKey ? { TAURI_SIGNING_PRIVATE_KEY: privateKey } : { TAURI_SIGNING_PRIVATE_KEY_PATH: privateKeyPath }),
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: password ?? "",
  };

  const version = tag.slice(1);
  const assets = expectedAssets(version);
  for (const { artifact, name } of assets) {
    const source = artifact ? join(artifactsDir, artifact, "macos", name) : join(releaseDir, name);
    const info = statSync(source, { throwIfNoEntry: false });
    if (!info?.isFile() || !info.size) throw new Error(`Missing updater asset: ${name}`);
  }

  // The workflow runs this after all OS signing and packaging is complete. Stage
  // all signatures and verify them before exposing any updater manifest.
  const staging = mkdtempSync(join(tmpdir(), "whisp-updater-"));
  try {
    const publicKeyPath = join(staging, "whisp.pub");
    writeFileSync(publicKeyPath, keyContents);
    const platforms = {};

    for (const { target, artifact, name } of assets) {
      const source = artifact ? join(artifactsDir, artifact, "macos", name) : join(releaseDir, name);
      const staged = join(staging, name);
      copyFileSync(source, staged);

      const signing = spawnSync(process.execPath, [tauriCli, "signer", "sign", staged], { env: signEnv });
      if (signing.status !== 0) {
        throw new Error(`Tauri could not sign ${name}. Check the updater signing key and password.`);
      }
      const signature = readFileSync(`${staged}.sig`, "utf8").trim();
      const signaturePath = `${staged}.minisig`;
      writeFileSync(signaturePath, Buffer.from(signature, "base64"));
      const verification = spawnSync(
        "minisign",
        ["-V", "-H", "-q", "-p", publicKeyPath, "-x", signaturePath, "-m", staged],
        { env: verifyEnv },
      );
      if (verification.error) throw new Error("Could not run minisign to verify updater signatures.");
      if (verification.status !== 0) {
        throw new Error(`Updater signature for ${name} did not verify against the configured public key.`);
      }

      platforms[target] = {
        url: `${upstream}/${repository}/releases/download/${tag}/${encodeURIComponent(name)}`,
        signature,
      };
    }

    for (const { artifact, name } of assets) {
      if (artifact) copyFileSync(join(staging, name), join(releaseDir, name));
      copyFileSync(join(staging, `${name}.sig`), join(releaseDir, `${name}.sig`));
    }

    const manifest = { version, notes: notes ?? "", pub_date: new Date().toISOString(), platforms };
    writeFileSync(join(releaseDir, "latest-v2.json"), `${JSON.stringify(manifest, null, 2)}\n`);
    return manifest;
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const config = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"));
    const tag = process.env.GITHUB_REF_NAME;
    const changelog = readFileSync("CHANGELOG.md", "utf8");
    const notes = changelog.split(/^## /m).find((section) => section.startsWith(`${tag} `));
    const manifest = publishUpdater({
      artifactsDir: "artifacts",
      releaseDir: "release",
      repository: process.env.GITHUB_REPOSITORY,
      tag,
      publicKey: config.plugins.updater.pubkey,
      notes: notes?.split("\n").slice(1).join("\n").trim(),
    });
    console.log(`Verified updater signatures for ${Object.keys(manifest.platforms).join(", ")}.`);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
