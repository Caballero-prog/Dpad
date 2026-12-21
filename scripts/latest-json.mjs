// Writes latest.json for a GitHub release: the file every Dpad asks for, to see
// whether there is a newer version (src-tauri/src/update.rs).
//
// After a signed build (docs/plan.md, "Releasing"):
//   node scripts/latest-json.mjs "What changed, in a sentence or two."
// Then upload the installer and latest.json to a release tagged v<version>.

import { readFileSync, writeFileSync } from 'node:fs'

const notes = process.argv[2]
if (!notes) {
  console.error('Say what changed: node scripts/latest-json.mjs "..."')
  process.exit(1)
}

const { version } = JSON.parse(readFileSync('package.json', 'utf8'))
const installer = `Dpad_${version}_x64-setup.exe`
const folder = 'target/release/bundle/nsis'
const signature = readFileSync(`${folder}/${installer}.sig`, 'utf8').trim()

const latest = {
  version,
  notes,
  pub_date: new Date().toISOString(),
  platforms: {
    'windows-x86_64': {
      signature,
      url: `https://github.com/Caballero-prog/Dpad/releases/download/v${version}/${installer}`,
    },
  },
}
writeFileSync(`${folder}/latest.json`, JSON.stringify(latest, null, 2) + '\n')
console.log(`${folder}/latest.json: version ${version}`)
