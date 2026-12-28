// 使用固定 Dubias 源码计算预期结果，输入均为公开样例。
import assert from 'node:assert/strict'
import { readFileSync, writeFileSync } from 'node:fs'
import { registerHooks } from 'node:module'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'

if (!process.argv[2])
  throw new Error('用法：node scripts/refresh-golden.mjs <固定提交的 Dubias 源码目录>')
const root = new URL('../', import.meta.url)
const checkout = resolve(process.argv[2])
const source = pathToFileURL(resolve(checkout, 'shared') + '/')
const read = name => JSON.parse(readFileSync(new URL(name, root), 'utf8'))
const version = read('backend/data/provenance.json')
const head = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: checkout, encoding: 'utf8' }).trim()
if (head !== version.detector_commit)
  throw new Error('上游提交与来源记录不一致')
execFileSync('git', ['diff', '--quiet', 'HEAD', '--', 'shared', 'data', 'sdk/rust/src'], { cwd: checkout })
const digest = bytes => createHash('sha256').update(bytes).digest('hex')
const detectorBytes = readFileSync(resolve(checkout, 'data/shared_detector.bin'))
const bankBytes = readFileSync(resolve(checkout, 'data/unified_bank.json'))
if (digest(detectorBytes) !== version.sha256['shared_detector.bin'] || digest(bankBytes) !== version.source_bank_sha256)
  throw new Error('上游检测器或模型库与来源记录不一致')
for (const [name, hash] of Object.entries(version.sha256)) {
  if (digest(readFileSync(new URL(`backend/data/${name}`, root))) !== hash)
    throw new Error(`本机离线资源与来源记录不一致：${name}`)
}
registerHooks({
  resolve(specifier, context, next) {
    if (context.parentURL?.startsWith(source.href) && ['./positional', './rerank', './rerank-wasm'].includes(specifier))
      return next(specifier + '.ts', context)
    return next(specifier, context)
  },
})
const { decodeDetector } = await import(new URL('detector-codec.ts', source))
const { analyzeSharedOutputs } = await import(new URL('shared-detector.ts', source))
const bank = JSON.parse(bankBytes)
const detector = decodeDetector(detectorBytes)
const { calibration } = detector
assert.equal(detector.rerank_version, 2)
assert.equal(detector.base_sha256, version.base_sha256)
assert.equal(calibration.fit_groups, 1429)
assert.equal(detector.model_ids.length, 90)
assert.deepEqual(detector.response_counts, bank.models.map(model => model.response_count))
assert.equal(digest(readFileSync(resolve(checkout, 'data/unified_reference.jsonl'))), version.source_reference_sha256)
assert.equal(bank.reference_sha256, version.source_reference_sha256)
assert.equal(detector.source_reference_sha256, bank.reference_sha256)
assert.equal(detector.calibration_sha256, version.calibration_sha256)
assert.equal(digest(JSON.stringify(calibration, null, 2) + '\n'), version.calibration_sha256)
assert.equal(calibration.binding.base_sha256, detector.base_sha256)
assert.equal(calibration.binding.reference_sha256, bank.reference_sha256)
assert.deepEqual(calibration.binding.model_ids, detector.model_ids)
assert.equal(detector.rerank.length, bank.models.length)
assert.equal(detector.rerank.reduce((sum, row) => sum + row[0], 0), calibration.fit_groups)
assert.ok(Number.isFinite(calibration.transition_tau) && calibration.transition_tau >= 0.001 && calibration.transition_tau <= 1000)
assert.deepEqual(read('backend/data/models.json'), {
  built_at: bank.built_at,
  models: bank.models.map(({ id, display_name, family, family_name, response_count }) =>
    ({ id, display_name, family, family_name, response_count })),
})
const path = 'backend/tests/detector/golden.json'
const cases = read(path).map(({ name, outputs }) => {
  const result = analyzeSharedOutputs(outputs, bank, detector, { allowPartial: true })
  if (result.used_outputs === 3 && result.sequence.model_like)
    assert.equal(result.calibration?.tau, calibration.transition_tau)
  // 插件保存已完成的挑战数和有限的诊断字段。「不像语言模型」由界面显示。
  const expected = {
    decision: result.decision ?? '',
    prediction: result.prediction,
    prediction_name: result.prediction ? result.prediction_name : '',
    probability: result.probability,
    family_prediction_name: result.family_prediction_name,
    used_outputs: result.used_outputs,
    sequence: result.sequence,
    diagnostics: result.diagnostics.map(({ index, parsed_numbers, minimum_numbers, accepted }) =>
      ({ index, parsed_numbers, minimum_numbers, accepted })),
    results: result.results,
  }
  return { name, outputs, expected }
})
writeFileSync(new URL(path, root), JSON.stringify(cases, null, 2) + '\n')
