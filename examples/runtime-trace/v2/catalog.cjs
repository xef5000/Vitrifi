#!/usr/bin/env node
const { readFile } = require('node:fs/promises');
const { Recorder } = require('../../../integrations/trace/vitrifi_trace.cjs');

class Rejected extends Error {}

async function lookup(allowed, attempt) {
  if (!allowed && !process.argv.includes('--late-rejection')) throw new Rejected();
  attempt('fs.read', 'Catalog');
  const catalog = await readFile(`${__dirname}/catalog.json`, 'utf8');
  if (!allowed) throw new Rejected();
  return JSON.parse(catalog);
}

const recorder = new Recorder(__dirname, ['Catalog.target.vitrifi'], ['catalog.cjs']);
async function main() {
  for (const allowed of [true, false]) {
    try {
      await recorder.invocation('Catalog', 'lookup', attempt => lookup(allowed, attempt), Rejected);
    } catch (error) {
      if (!(error instanceof Rejected)) throw error;
    }
  }
  console.log(JSON.stringify(recorder.report('complete')));
}

main().catch(() => {
  console.log(JSON.stringify(recorder.report('failed')));
  process.exitCode = 1;
});
