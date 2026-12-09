import ghidra.app.decompiler.DecompInterface;
import ghidra.app.decompiler.DecompileResults;
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.listing.Function;

/**
 * Decompile the function containing each hexadecimal address given as a
 * script argument and print the pseudocode.
 *
 * Addresses need not be function entries: an interior address resolves to the
 * containing function, which is how a call site found in the disassembly turns
 * into pseudocode.
 */
public class Decomp extends GhidraScript {
    @Override
    public void run() throws Exception {
        DecompInterface di = new DecompInterface();
        di.openProgram(currentProgram);
        for (String arg : getScriptArgs()) {
            Address addr = currentProgram.getAddressFactory().getDefaultAddressSpace().getAddress(arg);
            Function f = getFunctionAt(addr);
            if (f == null) {
                f = getFunctionContaining(addr);
            }
            if (f == null) {
                println("NO FUNCTION at " + arg);
                continue;
            }
            DecompileResults r = di.decompileFunction(f, 120, monitor);
            println("=== " + f.getEntryPoint() + " " + f.getName() + " ===");
            if (r != null && r.decompileCompleted()) {
                println(r.getDecompiledFunction().getC());
            } else {
                println("DECOMPILE FAILED: " + (r == null ? "null" : r.getErrorMessage()));
            }
        }
        di.dispose();
    }
}
