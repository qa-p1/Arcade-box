import assert from 'node:assert/strict';
import test from 'node:test';

import { START, LOGIC, connectionProblem, describeTrigger, flowProblems, fromPipeline, fromTemplate, outputTypes, toPipeline, TEMPLATES } from '../src/lib/flow-model.ts';

const tools = [
  { id: 'resize', name: 'Resize', inputs: ['file/image'], outputs: ['file/image'] },
  { id: 'ocr', name: 'Read text', inputs: ['file/image'], outputs: ['text/plain'] },
  { id: 'upper', name: 'Upper case', inputs: ['text/plain'], outputs: ['text/plain'] },
];
const node = (id, type, toolId, x = 0, y = 0, options = {}) => ({ id, type, position: { x, y }, data: { toolId, options } });
const wire = (source, target, handle = 'out-0') => ({ id: `${source}->${target}`, source, target, sourceHandle: handle, targetHandle: 'in' });

test('a canvas becomes a pipeline: Start is the external input, If keeps its sides, Merge keeps top-to-bottom order', () => {
  const nodes = [node(START, 'start', START), node('check', 'logic', LOGIC.if, 260, 0, { test: { field: 'size', op: 'greater', value: '1 MB' } }),
    node('small', 'tool', 'resize', 520, 0), node('big', 'tool', 'resize', 520, 200), node('join', 'logic', LOGIC.merge, 780, 0)];
  const edges = [wire(START, 'check'), wire('check', 'big', 'out-0'), wire('check', 'small', 'out-1'), wire('big', 'join'), wire('small', 'join')];
  const pipeline = toPipeline('photos', 'Photos', 1, nodes, edges);
  assert.deepEqual(pipeline.outputNodes, ['join']);
  assert.deepEqual(pipeline.nodes.find((n) => n.id === 'check').inputs, [{ kind: 'external', index: 0 }]);
  assert.deepEqual(pipeline.nodes.find((n) => n.id === 'small').inputs, [{ kind: 'node', nodeId: 'check', outputIndex: 1 }]);
  assert.deepEqual(pipeline.nodes.find((n) => n.id === 'join').inputs.map((i) => i.nodeId), ['small', 'big']);
  const back = fromPipeline(pipeline, null, (n) => n.toolId);
  assert.equal(back.nodes.length, 5);
  assert.equal(back.edges.length, 5);
  assert.equal(back.nodes.find((n) => n.id === 'check').type, 'logic');
});

test('wires are refused for loops, a second input, Start, and types that do not fit', () => {
  const nodes = [node(START, 'start', START), node('ocr', 'tool', 'ocr'), node('upper', 'tool', 'upper'), node('resize', 'tool', 'resize')];
  const edges = [wire(START, 'ocr'), wire('ocr', 'upper')];
  assert.equal(connectionProblem('ocr', 'out-0', 'upper', nodes, edges, tools, 'file/image'), 'This block already has an input. Use Merge to join two wires.');
  assert.match(connectionProblem('upper', 'out-0', 'ocr', nodes, [wire('ocr', 'upper')], tools, 'file/image'), /loop/);
  assert.match(connectionProblem('upper', 'out-0', START, nodes, edges, tools, 'file/image'), /Start/);
  assert.match(connectionProblem('upper', 'out-0', 'resize', nodes, edges, tools, 'file/image'), /can't take/);
  assert.equal(connectionProblem(START, 'out-0', 'resize', nodes, edges, tools, 'file/image'), '');
});

test('a logic block carries the type of what feeds it', () => {
  const nodes = [node(START, 'start', START), node('ocr', 'tool', 'ocr'), node('pause', 'logic', LOGIC.wait)];
  assert.deepEqual(outputTypes('pause', nodes, [wire(START, 'ocr'), wire('ocr', 'pause')], tools, 'file/image'), ['text/plain']);
  assert.deepEqual(outputTypes('pause', nodes, [], tools, 'file/image'), ['*']);
});

test('problems name what is missing', () => {
  const nodes = [node(START, 'start', START), node('save', 'logic', LOGIC.save, 0, 0, { folder: '' })];
  const problems = flowProblems(nodes, [], tools, 'file/image', () => '');
  assert.ok(problems.includes('Connect Start to the first block.'));
  assert.ok(problems.includes('Save to folder needs a wire into it.'));
  assert.ok(problems.includes('Choose the folder Save to folder puts files in.'));
});

test('triggers read as plain sentences and every template is wired', () => {
  assert.equal(describeTrigger({ kind: 'folder', path: '/home/you/Downloads', pattern: '*.pdf' }), 'New *.pdf file in Downloads');
  assert.equal(describeTrigger({ kind: 'schedule', every: { unit: 'week', day: 4, at: '18:00' } }), 'Every Friday at 18:00');
  assert.equal(describeTrigger({ kind: 'schedule', every: { unit: 'minutes', n: 1 } }), 'Every minute');
  for (const template of TEMPLATES) {
    const { nodes, edges } = fromTemplate(template);
    assert.equal(edges.length, template.blocks.length, template.id);
    assert.ok(edges.every((e) => nodes.some((n) => n.id === e.source) && nodes.some((n) => n.id === e.target)), template.id);
  }
});
