import Fastify from 'fastify'
const api = Fastify()
async function handler() {}
api.get('/control', handler)
const other = { get() {}, route() {}, register() {} }
other.get('/decoy', handler)
other.route({ method: 'GET', url: '/decoy', handler: handler })
other.register(async (child) => {
  child.get('/decoy', handler)
}, { prefix: '/v1' })

api.register(async (child) => {
  child.get('/unknown', handler)
  child.register(async (nested) => {
    nested.get('/also-unknown', handler)
  }, { prefix: '/v2' })
}, { prefix: readPrefix() })
api.register(async (child) => {
  child.route({ method: 'GET', url: '/compound', handler: handler })
  child.register(async (nested) => {
    nested.get('/compound-child', handler)
  }, { prefix: '/v2' })
}, { prefix: '/api/' + tenant + '/v1' })
api.register(async (child) => {
  child.get('/overridden', handler)
}, { prefix: '/static', ...opts })
api.register(async (child) => {
  child.get('/computed', handler)
}, { [key]: '/dynamic' })
api.register(async (child) => {
  child.get('/options', handler)
}, options)
api.register(async (child, api) => {
  api.get('/shadowed', handler)
})
api.get(dynamicPath, handler)
api.route({ method: 'POST', url: '/spread', handler: handler, ...opts })
api.route({ method: 'GET', url: '/override', handler: handler, url: path })
api.route({ method: verb, url: '/dynamic', handler: handler })
api.route({ method: 'GET', url: '/indirect', handler: chooseHandler() })
api.get('/missing', missingHandler)
function unrelated(api) {
  api.get('/shadow', handler)
}
