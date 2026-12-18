// A test player: joins an offline-mode server, runs one command, reports.
// usage: node bot.js <host> <port> <name> <command>
const mineflayer = require('mineflayer')
const [host, port, name, cmd] = process.argv.slice(2)
const bot = mineflayer.createBot({ host, port: Number(port), username: name, auth: 'offline' })
bot.once('spawn', () => {
  console.log('SPAWNED', JSON.stringify(bot.entity.position))
  setTimeout(() => { bot.chat(cmd); console.log('SENT', cmd) }, 4000)
  setTimeout(() => {
    console.log('POS', JSON.stringify(bot.entity.position), bot.game.dimension)
    bot.quit(); setTimeout(() => process.exit(0), 1000)
  }, 30000)
})
bot.on('messagestr', m => console.log('MSG', m))
bot.on('kicked', r => { console.log('KICKED', JSON.stringify(r)); process.exit(2) })
bot.on('error', e => { console.log('ERROR', e.message); process.exit(3) })
