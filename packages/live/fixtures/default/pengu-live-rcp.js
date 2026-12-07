// What a plugin sees of the RCP hooks and the socket. Its init runs before
// the client's own plugins register, and its callbacks wrap one of them.
export function init({ rcp, socket }) {
  const record = ((window.__penguLive ??= {}).rcp = { order: [] });

  // The loader holds rcp-fe-common-libs until every plugin's init is done.
  record.commonLibsAtInit = typeof rcp.get('rcp-fe-common-libs');

  rcp.preInit('rcp-fe-lol-shared-components', (provider) => {
    record.order.push('preInit');
    record.provider = typeof provider;
  });
  rcp.postInit('rcp-fe-lol-shared-components', (api) => {
    record.order.push('postInit');
    record.api = typeof api;
  });
  rcp.whenReady('rcp-fe-lol-shared-components').then(() => record.order.push('whenReady'));

  const handle = socket.observe('lol-summoner/v1/current-summoner', () => {});
  record.socket = {
    observed: typeof handle?.disconnect,
    first: handle.disconnect(),
    second: handle.disconnect(),
  };
}
