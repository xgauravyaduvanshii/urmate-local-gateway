#!/usr/bin/env node
'use strict';
/**
 * Urmate Local Gateway — entry point.
 * Owner: Gaurav Kumar Yadav — urmate.tech
 * Usage: node server.js   (PORT / HOST env override, default 127.0.0.1:10100)
 */
const { startServer, createGatewayServer } = require('./src/server');

if (require.main === module) {
  startServer()
    .then(({ server }) => {
      const shutdown = () => server.close(() => process.exit(0));
      process.on('SIGINT', shutdown);
      process.on('SIGTERM', shutdown);
    })
    .catch((e) => {
      if (e.code === 'EADDRINUSE') {
        console.error('Port already in use — is the gateway already running? Set PORT to use another port.');
      } else {
        console.error(e);
      }
      process.exit(1);
    });
}

module.exports = { startServer, createGatewayServer };
