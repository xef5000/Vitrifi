// Explicit, in-memory v2 observations. No automatic instrumentation.
const { createHash } = require('node:crypto');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');

class Recorder {
  constructor(root, targets, sources) {
    const manifest = paths => paths.map(path => ({
      path, sha256: createHash('sha256').update(readFileSync(join(root, path))).digest('hex'),
    }));
    this.capture = { targets: manifest(targets), sources: manifest(sources) };
    this.calls = [];
  }

  async invocation(feature, operation, run, Rejection) {
    const call = { feature, operation, effects: [], outcome: 'unknown', complete: false };
    this.calls.push(call);
    const attempt = (action, resource) => {
      if (call.complete) throw new Error('invocation closed');
      call.effects.push({ action, resource });
    };
    try {
      const value = await run(attempt);
      call.outcome = 'success';
      return value;
    } catch (error) {
      call.outcome = Rejection && error instanceof Rejection ? 'rejection' : 'error';
      throw error;
    } finally {
      call.complete = true;
    }
  }

  report(state) {
    return { version: 2, capture: { ...this.capture, state }, invocations: this.calls };
  }
}

module.exports = { Recorder };
