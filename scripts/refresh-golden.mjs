// 使用固定 LM Detector 源码计算预期结果；输入均为公开样例。
import { readFileSync, writeFileSync } from 'node:fs'
import { registerHooks } from 'node:module'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { createHash } from 'node:crypto'

if (!process.argv[2])
  throw new Error('用法：node scripts/refresh-golden.mjs <固定提交的 lm-detector 源码目录>')
const root = new URL('../', import.meta.url)
const source = pathToFileURL(resolve(process.argv[2], 'shared') + '/')
registerHooks({
  resolve(specifier, context, next) {
    if (context.parentURL?.startsWith(source.href) && specifier === './positional')
      return next('./positional.ts', context)
    return next(specifier, context)
  },
})
const { decodeDetector } = await import(new URL('detector-codec.ts', source))
const { analyzeSharedOutputs } = await import(new URL('shared-detector.ts', source))
const read = name => JSON.parse(readFileSync(new URL(name, root), 'utf8'))
const data = readFileSync(new URL('backend/data/shared_detector.bin', root))
const version = read('backend/data/provenance.json')
if (createHash('sha256').update(data).digest('hex') !== version.sha256['shared_detector.bin'])
  throw new Error('检测库与来源记录的摘要不一致')
const bank = read('backend/data/models.json')
const detector = decodeDetector(data)
const path = 'backend/tests/detector/golden.json'
const cases = read(path).map(({ name, outputs }) => {
  const result = analyzeSharedOutputs(outputs, bank, detector, { allowPartial: true })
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
