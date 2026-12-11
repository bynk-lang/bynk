// The tail consumer: print every batch it receives, one JSON line per batch, for run.sh to read.
export default {
  async fetch() {
    return new Response("tail worker up");
  },
  async tail(events) {
    console.log("TAIL_EVENT " + JSON.stringify(events));
  },
};
