import Fastify from 'fastify'

const api = Fastify()
async function status() { return 'ok' }
async function listOrders() { return [] }
async function addOrder() {}
async function cancelOrder() {}

api.get('/status', status)
api.route({ handler: status, url: '/ready', method: 'HEAD' })
api.register(async function orders(shop) {
  shop.get('/orders', listOrders)
  shop.register(async (v2) => {
    v2.post('/orders', { schema: {} }, addOrder)
    v2.route({
      method: 'DELETE',
      path: '/orders/:id',
      handler: cancelOrder
    })
  }, { prefix: '/v2' })
}, { prefix: '/shop' })
