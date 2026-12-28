// Run the release gate from an offline fixture directory. Never silently skip a corpus.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync, statSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

const cwd = fileURLToPath(new URL('../', import.meta.url));
const env = { ...process.env };
for (const key of ['RH_TEXT_UCD', 'RH_TEXT_COLOR_STRIKE', 'RH_TEXT_COLR_V1', 'RH_TEST_CJK_TTC', 'RH_TEST_FONT_PRESETS','RH_TEXT_WORLD']) {
    assert(env[key], 'Missing ' + key);
    env[key] = resolve(env[key]);
    assert(statSync(env[key]).isDirectory() === ['RH_TEXT_UCD', 'RH_TEST_FONT_PRESETS'].includes(key), key);
}
const hashes = {
    'GraphemeBreakTest.txt':'E2D134D2C52919BACE503EBB6A551C1855FE1A1FAEC18478C78FFF254A1793EC',
    'LineBreakTest.txt':'371BDE4052AA593B108684AE292D8EA2DBB93C19990E0CDF416FA7239557AAC3',
    'BidiCharacterTest.txt':'D04A51A90052DCD71C4E91EE5B3A9D973EE35C12406B5A99875AC8163C8F2804',
    'BidiTest.txt':'93E5EB9D88CA89DCF895F5576486A3363762AD2AA8F2DB2FA56FE60CB82B9520',
};
function check(file, expected) {
    const digest = createHash('sha256').update(readFileSync(file)).digest('hex').toUpperCase();
    assert.equal(digest, expected, 'Unexpected fixture ' + file);
}
for (const [file, sha] of Object.entries(hashes)) check(resolve(env.RH_TEXT_UCD, file), sha);
check(env.RH_TEXT_COLR_V1, 'B8E25EA68DB82F9E4D0AEE921F4420BE2BE39887BD5C893A2AD98710531F9D0C');
check(env.RH_TEXT_COLOR_STRIKE, '15671215AB769FDC7162A045D56FD7D7E477C51B04E6B3C761D914D8FDD6CC44');
for (const args of [['--workspace'], ['-p','rh_text','--','--include-ignored','--nocapture']]) {
    execFileSync('cargo', ['test','--offline','--locked',...args], { cwd, env, stdio:'inherit' });
}
