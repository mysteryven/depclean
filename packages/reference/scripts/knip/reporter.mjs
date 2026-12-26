// Prints each test case as a line of JSON.
export default async function* reporter(events) {
  for await (const { type, data } of events) {
    if (!['test:pass', 'test:fail'].includes(type) || data.details.type === 'suite') continue;
    const { name, file, skip, todo } = data;
    const skipped = skip !== undefined || todo !== undefined;
    yield `${JSON.stringify({ name, file, passed: type === 'test:pass', skipped })}\n`;
  }
}
