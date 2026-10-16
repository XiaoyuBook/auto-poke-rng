// Built-in BDSP operations use the resident controller's ordered sequence API.
// Durations match the original ECS, including waits after releasing each key.
function bdspActions(action) {
  const wait = duration_ms => ({ kind: 'wait', duration_ms });
  const tap = (key, duration) => [{ kind: 'button', key, down: true }, wait(duration), { kind: 'button', key, down: false }];
  switch (action) {
    case 'reverse_page': return [...tap('RIGHT', 100), wait(2000)];
    case 'exit_zoom': return [wait(2000), ...tap('HOME', 100), wait(50), ...tap('HOME', 100), wait(1000)];
    case 'record_shiny': return tap('CAPTURE', 5000);
    default: throw Error('BDSP 内置控制动作无效');
  }
}

module.exports = { bdspActions };
