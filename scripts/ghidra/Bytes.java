import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;

/**
 * Print the loaded bytes at an address.
 *
 * Usage: `-postScript Bytes.java 0x6dd618 8` prints eight bytes.
 */
public class Bytes extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        Address addr = currentProgram.getAddressFactory().getDefaultAddressSpace().getAddress(args[0]);
        int len = args.length > 1 ? Integer.decode(args[1]) : 16;
        byte[] bytes = new byte[len];
        int read = currentProgram.getMemory().getBytes(addr, bytes);
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < read; i++) {
            sb.append(String.format("%02x", bytes[i]));
        }
        println(addr + " (" + read + " bytes): " + sb);
    }
}
