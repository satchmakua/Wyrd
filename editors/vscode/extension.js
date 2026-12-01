// @ts-check
'use strict';
// VS Code loads this file. The client is client.js, handed VS Code's API here so that a
// test can hand it a stand-in instead.
module.exports = require('./client.js')(require('vscode'));
