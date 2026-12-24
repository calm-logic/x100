export default {
  connectTLS(): never {
    throw new Error('the web preview has no TCP socket');
  },
};
